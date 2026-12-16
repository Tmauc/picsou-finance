//! RecurringDetectionService: groups the member's recent rows by merchant identity, then by amount
//! when a merchant bills several subscriptions, and upserts a series for every regular group, with a confidence score, silent auto-confirmation of a
//! high-confidence fixed amount, price-change tracking and transaction back-links. An IGNORED
//! series is never resurrected and auto-confirmation only promotes a SUGGESTED one.
//!
//! Java computes the ratios and the score in double; they are computed here in Decimal, which
//! agrees except where a value lands within rounding noise of a threshold.

use chrono::{Days, NaiveDate};
use rust_decimal::{Decimal, RoundingStrategy};

use super::recurring::{self, RecurringStatus, Series};
use super::repo;
use crate::AppState;
use crate::db::{AsDbHandle, DbHandle};
use crate::error::AppResult;
use crate::ledger::merchants;
use crate::ledger::model::{RecurringCadence, Transaction};
use crate::ledger::sync_values::{java_is_blank, java_trim};

const MIN_OCCURRENCES: usize = 3;
const LOOKBACK_DAYS: u64 = 400;
const RECENT_WINDOW: usize = 4;
const AUTO_CONFIRM_MIN_OCCURRENCES: usize = 3;

fn dec(text: &str) -> Decimal {
    text.parse().expect("a decimal literal")
}

/// Each gap must sit within this fraction of the median gap.
fn interval_tolerance() -> Decimal {
    dec("0.30")
}

fn fixed_tolerance() -> Decimal {
    dec("0.15")
}

fn variable_tolerance() -> Decimal {
    dec("0.40")
}

fn price_change_pct() -> Decimal {
    dec("0.05")
}

fn auto_confirm_confidence() -> Decimal {
    dec("0.80")
}

/// Lower case, trimmed, inner whitespace collapsed.
pub fn normalise(value: Option<&str>) -> String {
    let Some(value) = value else {
        return String::new();
    };
    let lowered = java_trim(value).to_lowercase();
    let mut out = String::with_capacity(lowered.len());
    let mut in_space = false;
    for c in lowered.chars() {
        if matches!(c, ' ' | '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r') {
            if !in_space {
                out.push(' ');
            }
            in_space = true;
        } else {
            out.push(c);
            in_space = false;
        }
    }
    out
}

fn resolved_label(tx: &Transaction) -> Option<String> {
    if let Some(label) = tx.merchant_label.as_deref().filter(|s| !java_is_blank(s)) {
        return Some(java_trim(label).to_owned());
    }
    if let Some(counterparty) = tx.counterparty.as_deref().filter(|s| !java_is_blank(s)) {
        return Some(java_trim(counterparty).to_owned());
    }
    let cleaned = merchants::normalize(None, Some(&tx.description));
    (!java_is_blank(&cleaned)).then_some(cleaned)
}

/// The clean merchant label when present, else the raw counterparty, else the normalized
/// description.
pub fn identity_key(tx: &Transaction) -> String {
    normalise(resolved_label(tx).as_deref())
}

/// Groups by identity in first-seen order, each group by date then id.
pub fn group_by_identity(transactions: Vec<Transaction>) -> Vec<Vec<Transaction>> {
    let mut keys: Vec<String> = Vec::new();
    let mut groups: Vec<Vec<Transaction>> = Vec::new();
    for tx in transactions {
        let key = identity_key(&tx);
        if key.is_empty() {
            continue;
        }
        match keys.iter().position(|k| *k == key) {
            Some(i) => groups[i].push(tx),
            None => {
                keys.push(key);
                groups.push(vec![tx]);
            }
        }
    }
    for group in &mut groups {
        group.sort_by_key(|t| (t.date, t.id));
    }
    groups
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmountClass {
    Fixed,
    Variable,
    Unstable,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub cadence: RecurringCadence,
    pub expected_amount: Decimal,
    pub amount_min: Decimal,
    pub amount_max: Decimal,
    pub is_variable: bool,
    pub confidence: Decimal,
    pub occurrences: usize,
    pub auto_confirm: bool,
    pub last_seen: NaiveDate,
    pub next_due: NaiveDate,
    pub label: String,
}

fn clamp01(v: Decimal) -> Decimal {
    v.clamp(Decimal::ZERO, Decimal::ONE)
}

/// RecurringCadence.fromMedianDays: the closest period, if within 25% of it.
pub fn cadence_from_median_days(median: Decimal) -> Option<RecurringCadence> {
    let periods = [
        (RecurringCadence::Weekly, 7),
        (RecurringCadence::Biweekly, 14),
        (RecurringCadence::Monthly, 30),
        (RecurringCadence::Quarterly, 91),
        (RecurringCadence::Yearly, 365),
    ];
    let mut best: Option<(RecurringCadence, Decimal)> = None;
    for (cadence, days) in periods {
        let days = Decimal::from(days);
        let ratio = (median - days).abs() / days;
        if best.is_none_or(|(_, r)| ratio < r) {
            best = Some((cadence, ratio));
        }
    }
    best.filter(|(_, r)| *r <= dec("0.25")).map(|(c, _)| c)
}

fn median_days(gaps: &[i64]) -> Decimal {
    let mut sorted = gaps.to_vec();
    sorted.sort_unstable();
    if sorted.is_empty() {
        return Decimal::ZERO;
    }
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        Decimal::from(sorted[mid])
    } else {
        Decimal::from(sorted[mid - 1] + sorted[mid]) / Decimal::TWO
    }
}

/// medianAmount: BigDecimal's exact divide by two keeps the sum's scale unless it needs one more.
pub fn median_amount(amounts: &[Decimal]) -> Decimal {
    let mut sorted = amounts.to_vec();
    sorted.sort();
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        return sorted[mid];
    }
    let sum = sorted[mid - 1] + sorted[mid];
    let mantissa = sum.mantissa();
    if mantissa % 2 == 0 {
        Decimal::from_i128_with_scale(mantissa / 2, sum.scale())
    } else {
        Decimal::from_i128_with_scale(mantissa * 5, sum.scale() + 1)
    }
}

fn gaps_are_regular(gaps: &[i64], median: Decimal) -> bool {
    let allowed = median * interval_tolerance();
    gaps.iter()
        .all(|g| (Decimal::from(*g) - median).abs() <= allowed)
}

pub fn classify_amounts(amounts: &[Decimal], median: Decimal) -> AmountClass {
    let med = median.abs();
    if med.is_zero() {
        return AmountClass::Unstable;
    }
    let max_rel = amounts
        .iter()
        .map(|a| (a.abs() - med).abs() / med)
        .fold(Decimal::ZERO, Decimal::max);
    if max_rel <= fixed_tolerance() {
        AmountClass::Fixed
    } else if max_rel <= variable_tolerance() {
        AmountClass::Variable
    } else {
        AmountClass::Unstable
    }
}

/// 0.45 regularity + 0.35 amount stability + 0.20 volume, rounded half-up to 3 decimals.
pub fn confidence(
    gaps: &[i64],
    median_gap: Decimal,
    recent: &[Decimal],
    median_amount: Decimal,
    occurrences: usize,
) -> Decimal {
    let mean_rel_gap = if gaps.is_empty() {
        Decimal::ZERO
    } else {
        gaps.iter()
            .map(|g| (Decimal::from(*g) - median_gap).abs() / median_gap)
            .sum::<Decimal>()
            / Decimal::from(gaps.len())
    };
    let regularity = clamp01(Decimal::ONE - mean_rel_gap / interval_tolerance());
    let med = median_amount.abs();
    let max_rel_amount = if med.is_zero() {
        Decimal::ONE
    } else {
        recent
            .iter()
            .map(|a| (a.abs() - med).abs() / med)
            .fold(Decimal::ZERO, Decimal::max)
    };
    let stability = clamp01(Decimal::ONE - max_rel_amount / variable_tolerance());
    let extra = Decimal::from(i64::try_from(occurrences).unwrap_or(i64::MAX) - 3);
    let volume = dec("0.4") + dec("0.6") * clamp01(extra / Decimal::from(3));
    let score = dec("0.45") * regularity + dec("0.35") * stability + dec("0.20") * volume;
    let mut rounded = score.round_dp_with_strategy(3, RoundingStrategy::MidpointAwayFromZero);
    rounded.rescale(3);
    rounded
}

fn clean_label(tx: &Transaction) -> String {
    resolved_label(tx).unwrap_or_default()
}

/// A step above 5% (and at least a cent) is a price change.
pub fn is_price_change(previous: Option<Decimal>, current: Decimal) -> bool {
    let Some(previous) = previous.filter(|p| !p.is_zero()) else {
        return false;
    };
    let diff = (current - previous).abs();
    if diff < dec("0.01") {
        return false;
    }
    diff / previous.abs() > price_change_pct()
}

/// Whether the group forms a regular series (fixed or variable amount).
pub fn analyse(txs: &[Transaction]) -> Option<Candidate> {
    if txs.len() < MIN_OCCURRENCES {
        return None;
    }
    let gaps: Vec<i64> = txs
        .windows(2)
        .map(|w| (w[1].date - w[0].date).num_days())
        .collect();
    let median_gap = median_days(&gaps);
    if median_gap <= Decimal::ZERO || !gaps_are_regular(&gaps, median_gap) {
        return None;
    }
    let cadence = cadence_from_median_days(median_gap)?;
    let amounts: Vec<Decimal> = txs.iter().map(|t| t.amount).collect();
    let recent = &amounts[amounts.len().saturating_sub(RECENT_WINDOW)..];
    let expected = median_amount(recent);
    let class = classify_amounts(recent, expected);
    if class == AmountClass::Unstable {
        return None;
    }
    let variable = class == AmountClass::Variable;
    // Stream.min/max keep the first of equal values, as the scale of a tie matters on output.
    let min = amounts
        .iter()
        .copied()
        .reduce(|a, b| if b < a { b } else { a })
        .unwrap_or(expected);
    let max = amounts
        .iter()
        .copied()
        .reduce(|a, b| if b > a { b } else { a })
        .unwrap_or(expected);
    let confidence = confidence(&gaps, median_gap, recent, expected, txs.len());
    let auto_confirm = !variable
        && txs.len() >= AUTO_CONFIRM_MIN_OCCURRENCES
        && confidence >= auto_confirm_confidence();
    let last = txs.last()?;
    Some(Candidate {
        cadence,
        expected_amount: expected,
        amount_min: min,
        amount_max: max,
        is_variable: variable,
        confidence,
        occurrences: txs.len(),
        auto_confirm,
        last_seen: last.date,
        next_due: recurring::next(cadence, last.date),
        label: clean_label(last),
    })
}

/// The charges of one merchant by amount tier: same direction, and at most 15% above the smallest
/// one of the tier. Two subscriptions billed under one name land in two tiers.
fn amount_tiers(group: &[Transaction]) -> Vec<Vec<Transaction>> {
    let mut sorted: Vec<&Transaction> = group.iter().collect();
    sorted.sort_by_key(|t| (t.amount > Decimal::ZERO, t.amount.abs(), t.id));
    let mut tiers: Vec<Vec<Transaction>> = Vec::new();
    for tx in sorted {
        let fits = tiers.last().and_then(|t| t.first()).is_some_and(|first| {
            (first.amount > Decimal::ZERO) == (tx.amount > Decimal::ZERO)
                && tx.amount.abs() <= first.amount.abs() * (Decimal::ONE + fixed_tolerance())
        });
        match tiers.last_mut() {
            Some(tier) if fits => tier.push(tx.clone()),
            _ => tiers.push(vec![tx.clone()]),
        }
    }
    for tier in &mut tiers {
        tier.sort_by_key(|t| (t.date, t.id));
    }
    tiers
}

/// Whether the latest charges are the same to the cent, as a subscription's are.
fn is_steady(group: &[Transaction]) -> bool {
    let recent = &group[group.len().saturating_sub(MIN_OCCURRENCES)..];
    recent.iter().all(|t| t.amount == recent[0].amount)
}

/// The regular series of one merchant: one for the whole group, or one per amount tier when
/// several subscriptions run side by side.
///
/// ponytail: a tier takes three charges to show, so one of several subscriptions that moves by
/// more than 15% keeps its old price until the third new charge.
pub fn series_of_group(group: Vec<Transaction>) -> Vec<(Candidate, Vec<Transaction>)> {
    let mut tiers: Vec<(Candidate, Vec<Transaction>)> = amount_tiers(&group)
        .into_iter()
        .filter_map(|tier| {
            let candidate = analyse(&tier).filter(|c| !c.is_variable)?;
            Some((candidate, tier))
        })
        .collect();
    // A tier that ends before another one starts is the same subscription at its former price.
    tiers.sort_by_key(|(_, tier)| (tier[0].date, tier[0].id));
    let mut running: Vec<(Candidate, Vec<Transaction>)> = Vec::new();
    for (mut candidate, tier) in tiers {
        let former = running
            .iter()
            .enumerate()
            .filter(|(_, (c, _))| {
                c.last_seen < tier[0].date
                    && (c.expected_amount > Decimal::ZERO) == (tier[0].amount > Decimal::ZERO)
            })
            .min_by_key(|(_, (c, _))| (c.expected_amount - candidate.expected_amount).abs())
            .map(|(i, _)| i);
        candidate.auto_confirm &= is_steady(&tier);
        let mut charges = former.map_or_else(Vec::new, |i| running.remove(i).1);
        charges.extend(tier);
        running.push((candidate, charges));
    }
    let explained = running.iter().map(|(_, t)| t.len()).sum::<usize>() == group.len();
    if running.len() > 1 && explained {
        return running;
    }
    if let Some(candidate) = analyse(&group) {
        return vec![(candidate, group)];
    }
    // Other purchases from the merchant are around: only a price repeated to the cent stands out.
    running.retain(|(_, charges)| is_steady(charges));
    running
}

/// Scans the last 400 days and upserts the detected series; returns how many were written.
pub async fn detect(state: &AppState, member_id: i64, today: NaiveDate) -> AppResult<i32> {
    let from = today
        .checked_sub_days(Days::new(LOOKBACK_DAYS))
        .unwrap_or(NaiveDate::MIN);
    let mut transactions = repo::detectable_between(&state.db, member_id, from, today).await?;
    repo::amounts_in_eur(&*state.ledger.prices, today, &mut transactions).await;
    // The grouping and the analysis are CPU only: done before the write transaction, so
    // SQLite's writer is held for the writes alone.
    let merchants: Vec<Vec<(Candidate, Vec<Transaction>)>> = group_by_identity(transactions)
        .into_iter()
        .map(|group| {
            let mut found = series_of_group(group);
            found.retain(|(candidate, _)| !java_is_blank(&candidate.label));
            found
        })
        .filter(|found| !found.is_empty())
        .collect();
    if merchants.is_empty() {
        return Ok(0);
    }
    let mut upserted = 0;
    let mut conn = state.db.begin().await?;
    // Read once, then kept current as candidates are saved, so a later candidate with the
    // same label sees the series an earlier one wrote, as a fresh read would.
    let mut known = recurring::series_of_member(&mut conn.as_handle(), member_id, None).await?;
    known.sort_by_key(|s| s.id);
    for found in &merchants {
        for ((candidate, group), existing) in found.iter().zip(match_known(&known, found)) {
            let existing = existing.map(|i| known[i].clone());
            if let Some(saved) = upsert(
                state,
                &mut conn.as_handle(),
                &known,
                existing,
                member_id,
                candidate,
                group,
            )
            .await?
            {
                known.retain(|s| s.id != saved.id);
                known.push(saved);
                known.sort_by_key(|s| s.id);
                upserted += 1;
            }
        }
    }
    conn.commit().await?;
    Ok(upserted)
}

/// The known series each candidate of one merchant continues, as an index in `known`: the one of
/// that name at about that price, else the one its charges are already linked to, else, for a
/// merchant with one series on each side, the one of that name whatever its price.
fn match_known(known: &[Series], found: &[(Candidate, Vec<Transaction>)]) -> Vec<Option<usize>> {
    let same_name = |s: &Series, c: &Candidate| {
        recurring::label_key(recurring::base_label(&s.label)) == recurring::label_key(&c.label)
    };
    let mut matched: Vec<Option<usize>> = vec![None; found.len()];
    for (slot, (candidate, _)) in found.iter().enumerate() {
        let expected = candidate.expected_amount;
        matched[slot] = known
            .iter()
            .enumerate()
            .filter(|(i, s)| {
                !matched.contains(&Some(*i))
                    && same_name(s, candidate)
                    && (s.expected_amount - expected).abs() <= expected.abs() * fixed_tolerance()
            })
            .min_by_key(|(_, s)| (s.expected_amount - expected).abs())
            .map(|(i, _)| i);
    }
    for (slot, (candidate, group)) in found.iter().enumerate() {
        if matched[slot].is_some() {
            continue;
        }
        let linked = group.iter().rev().find_map(|t| t.recurring_series_id);
        matched[slot] = known
            .iter()
            .position(|s| {
                // One ignored series never hides the several a merchant turns out to have.
                Some(s.id) == linked && (found.len() == 1 || s.status != RecurringStatus::Ignored)
            })
            .filter(|i| !matched.contains(&Some(*i)));
        if matched[slot].is_none() && found.len() == 1 {
            let mut named = (0..known.len()).filter(|i| same_name(&known[*i], candidate));
            matched[slot] = named.next().filter(|_| named.next().is_none());
        }
    }
    matched
}

/// Labels are unique per member: the first series of a merchant takes its name, the next ones
/// add their price. None when both are taken, or too long for the column.
fn free_label(known: &[Series], own_id: i64, c: &Candidate) -> Option<String> {
    let priced = recurring::priced_label(&c.label, c.expected_amount);
    [c.label.clone(), priced].into_iter().find(|label| {
        let key = recurring::label_key(label);
        label.chars().count() <= 255
            && !known
                .iter()
                .any(|s| s.id != own_id && recurring::label_key(&s.label) == key)
    })
}

async fn upsert(
    state: &AppState,
    conn: &mut DbHandle<'_>,
    known: &[Series],
    existing: Option<Series>,
    member_id: i64,
    c: &Candidate,
    group: &[Transaction],
) -> AppResult<Option<Series>> {
    if existing
        .as_ref()
        .is_some_and(|s| s.status == RecurringStatus::Ignored)
    {
        return Ok(None);
    }
    let mut series = match existing {
        Some(mut s) => {
            if is_price_change(Some(s.expected_amount), c.expected_amount) {
                s.previous_amount = Some(s.expected_amount);
                s.price_changed_at = Some(c.last_seen);
                // A price in the name follows the price, unless the member renamed the series.
                let base = recurring::base_label(&s.label);
                if s.label == recurring::priced_label(base, s.expected_amount)
                    && let Some(label) = free_label(known, s.id, c)
                {
                    s.label = label;
                }
            }
            s
        }
        None => {
            let Some(label) = free_label(known, 0, c) else {
                return Ok(None);
            };
            Series {
                id: 0,
                label,
                counterparty: None,
                expected_amount: c.expected_amount,
                cadence: c.cadence,
                status: RecurringStatus::Suggested,
                next_due_date: None,
                last_seen_date: None,
                category_id: None,
                category_name: None,
                category_color: None,
                category_icon: None,
                confidence: None,
                amount_min: None,
                amount_max: None,
                is_variable: false,
                previous_amount: None,
                price_changed_at: None,
                auto_confirmed: false,
            }
        }
    };
    let latest = group.last().expect("a detected group is never empty");
    series.counterparty.clone_from(&latest.counterparty);
    series.expected_amount = c.expected_amount;
    series.amount_min = Some(c.amount_min);
    series.amount_max = Some(c.amount_max);
    series.is_variable = c.is_variable;
    series.confidence = Some(c.confidence);
    series.cadence = c.cadence;
    series.last_seen_date = Some(c.last_seen);
    series.next_due_date = Some(c.next_due);
    if series.status == RecurringStatus::Suggested && c.auto_confirm {
        series.status = RecurringStatus::Confirmed;
        series.auto_confirmed = true;
    }
    let id = recurring::save(&mut *conn, member_id, &series, state.clock.now()).await?;
    series.id = id;
    let to_link: Vec<i64> = group
        .iter()
        .filter(|t| t.recurring_series_id != Some(id))
        .map(|t| t.id)
        .collect();
    if !to_link.is_empty() {
        crate::db::query("UPDATE \"transaction\" SET recurring_series_id = $1 WHERE id = ANY($2)")
            .bind(id)
            .bind(&to_link)
            .execute(&mut *conn)
            .await?;
    }
    Ok(Some(series))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn median_amount_divides_like_big_decimal() {
        assert_eq!(
            median_amount(&[dec("-9.99"), dec("-10.00")]).to_string(),
            "-9.995"
        );
        assert_eq!(
            median_amount(&[dec("-10.00"), dec("-12.00")]).to_string(),
            "-11.00"
        );
        assert_eq!(
            median_amount(&[dec("1"), dec("2"), dec("9")]).to_string(),
            "2"
        );
    }

    #[test]
    fn normalise_collapses_case_and_whitespace() {
        assert_eq!(normalise(Some("  NETFLIX   EU \t")), "netflix eu");
        assert_eq!(normalise(None), "");
    }

    #[test]
    fn price_change_needs_more_than_five_percent_and_a_cent() {
        assert!(is_price_change(Some(dec("-10.00")), dec("-11.00")));
        assert!(!is_price_change(Some(dec("-10.00")), dec("-10.40")));
        assert!(!is_price_change(Some(dec("0.10")), dec("0.105")));
        assert!(!is_price_change(None, dec("-11.00")));
        assert!(!is_price_change(Some(Decimal::ZERO), dec("-11.00")));
    }

    #[test]
    fn cadence_matches_the_closest_period_within_a_quarter() {
        assert_eq!(
            cadence_from_median_days(dec("31")),
            Some(RecurringCadence::Monthly)
        );
        assert_eq!(
            cadence_from_median_days(dec("7")),
            Some(RecurringCadence::Weekly)
        );
        assert_eq!(cadence_from_median_days(dec("200")), None);
    }

    fn day(text: &str) -> NaiveDate {
        text.parse().expect("a date literal")
    }

    fn make_tx(
        id: i64,
        date: &str,
        description: &str,
        counterparty: Option<&str>,
        merchant_label: Option<&str>,
    ) -> Transaction {
        Transaction {
            id,
            account_id: 1,
            date: day(date),
            description: description.to_owned(),
            amount: dec("-19.99"),
            kind: None,
            category: None,
            category_id: None,
            category_manual: false,
            counterparty: counterparty.map(str::to_owned),
            merchant_label: merchant_label.map(str::to_owned),
            merchant_brand_id: None,
            ai_suggested_category_id: None,
            ai_confidence: None,
            external_id: None,
            recurring_series_id: None,
            native_currency: "EUR".to_owned(),
            created_at: chrono::DateTime::<chrono::Utc>::default(),
            is_manual: false,
            budget_neutral: false,
            external_transaction_id: None,
            tx_type: None,
            ticker: None,
            name: None,
            quantity: None,
            price_per_unit: None,
            fees: None,
            personal_share_percent: None,
            personal_share_manual: false,
            is_exceptional: false,
        }
    }

    #[test]
    fn identity_and_label_fall_back_to_normalized_description_without_merchant_or_counterparty() {
        let sepa = make_tx(
            1,
            "2026-02-01",
            "  PRLV SEPA FREE MOBILE 01/02/2026 987654  ",
            None,
            None,
        );
        assert_eq!(identity_key(&sepa), "free mobile");
        assert_eq!(clean_label(&sepa), "Free Mobile");

        let card = make_tx(
            2,
            "2026-01-05",
            "CB NETFLIX.COM 05/01/2026 123456******7",
            Some("\t "),
            Some("   "),
        );
        assert_eq!(identity_key(&card), "netflix.com");
        assert_eq!(clean_label(&card), "Netflix.com");

        let blank = make_tx(3, "2026-01-05", "   \t  ", None, None);
        assert_eq!(identity_key(&blank), "");
        assert_eq!(clean_label(&blank), "");
    }

    #[test]
    fn identity_key_precedence_keeps_merchant_label_then_counterparty_before_description() {
        let with_label = make_tx(
            1,
            "2026-01-05",
            "PRLV SEPA OTHER 05/01/2026 1001",
            Some("SPOTIFY AB"),
            Some("  Spotify  "),
        );
        assert_eq!(identity_key(&with_label), "spotify");
        assert_eq!(clean_label(&with_label), "Spotify");

        let with_counterparty = make_tx(
            2,
            "2026-01-05",
            "PRLV SEPA OTHER 05/01/2026 1002",
            Some("  EDF   SA "),
            Some("   "),
        );
        assert_eq!(identity_key(&with_counterparty), "edf sa");
        assert_eq!(clean_label(&with_counterparty), "EDF   SA");

        let from_description = make_tx(
            3,
            "2026-01-05",
            "PRLV SEPA NAVIGO 05/10/2025 1001",
            Some("   "),
            None,
        );
        assert_eq!(identity_key(&from_description), "navigo");
        assert_eq!(clean_label(&from_description), "Navigo");
    }

    #[test]
    fn group_by_identity_merges_unenriched_descriptions_with_varying_dates_and_enriched_rows() {
        let txs = vec![
            make_tx(
                3,
                "2025-12-05",
                "PRLV SEPA NAVIGO 05/12/2025 1003",
                None,
                None,
            ),
            make_tx(
                1,
                "2025-10-05",
                "PRLV SEPA NAVIGO 05/10/2025 1001",
                None,
                None,
            ),
            make_tx(
                4,
                "2026-01-05",
                "NAVIGO PASS JANVIER",
                Some("IDF MOBILITES"),
                Some("Navigo"),
            ),
            make_tx(
                2,
                "2025-11-05",
                "PRLV SEPA NAVIGO 05/11/2025 1002",
                None,
                None,
            ),
        ];

        let groups = group_by_identity(txs);
        assert_eq!(groups.len(), 1);
        let ids: Vec<i64> = groups[0].iter().map(|t| t.id).collect();
        assert_eq!(ids, vec![1, 2, 3, 4]);

        let candidate = analyse(&groups[0]).expect("expected recurring candidate");
        assert_eq!(candidate.label, "Navigo");
        assert_eq!(candidate.cadence, RecurringCadence::Monthly);
        assert_eq!(candidate.occurrences, 4);
        assert!(candidate.auto_confirm);
    }

    #[test]
    fn group_by_identity_skips_blank_descriptions_and_keeps_opaque_dated_rows_separate() {
        let opaque_oct = make_tx(3, "2025-10-05", "CB 05/10/2025 123456******7", None, None);
        assert_eq!(identity_key(&opaque_oct), "cb 05/10/2025 123456******7");
        assert_eq!(clean_label(&opaque_oct), "Cb 05/10/2025 123456******7");

        let txs = vec![
            make_tx(1, "2025-10-05", "", None, None),
            make_tx(2, "2025-11-05", "   \t  ", Some(" "), Some("")),
            opaque_oct,
            make_tx(4, "2025-11-05", "CB 05/11/2025 123456******7", None, None),
            make_tx(5, "2025-12-05", "CB 05/12/2025 123456******7", None, None),
        ];

        let groups = group_by_identity(txs);
        assert_eq!(groups.len(), 3);
        assert!(groups.iter().all(|g| g.len() == 1));
        assert!(groups.iter().all(|g| analyse(g).is_none()));
    }

    fn charges(amounts: &[(&str, &str)]) -> Vec<Transaction> {
        (1..)
            .zip(amounts)
            .map(|(id, (date, amount))| {
                let mut tx = make_tx(id, date, "x", None, Some("FREE"));
                tx.amount = dec(amount);
                tx
            })
            .collect()
    }

    fn expected(group: Vec<Transaction>) -> Vec<(String, usize)> {
        let mut found: Vec<(String, usize)> = series_of_group(group)
            .iter()
            .map(|(c, charges)| (c.expected_amount.to_string(), charges.len()))
            .collect();
        found.sort();
        found
    }

    #[test]
    fn two_subscriptions_of_one_merchant_are_two_series_and_a_new_price_is_not() {
        let both = [
            ("2025-10-02", "-19.99"),
            ("2025-10-15", "-39.99"),
            ("2025-11-02", "-19.99"),
            ("2025-11-15", "-39.99"),
            ("2025-12-02", "-19.99"),
            ("2025-12-15", "-39.99"),
        ];
        assert_eq!(
            expected(charges(&both)),
            [("-19.99".to_owned(), 3), ("-39.99".to_owned(), 3)]
        );

        let risen = [
            ("2025-07-02", "-10.00"),
            ("2025-08-02", "-10.00"),
            ("2025-09-02", "-10.00"),
            ("2025-10-02", "-19.99"),
            ("2025-11-02", "-19.99"),
            ("2025-12-02", "-19.99"),
            ("2026-01-02", "-19.99"),
        ];
        assert_eq!(expected(charges(&risen)), [("-19.99".to_owned(), 7)]);
    }

    #[test]
    fn a_subscription_shows_among_purchases_but_purchases_never_look_like_one() {
        let store = [
            ("2025-10-02", "-2.99"),
            ("2025-10-09", "-49.00"),
            ("2025-11-02", "-2.99"),
            ("2025-11-28", "-7.99"),
            ("2025-12-02", "-2.99"),
        ];
        assert_eq!(expected(charges(&store)), [("-2.99".to_owned(), 3)]);

        let groceries = [
            ("2025-12-01", "-51.20"),
            ("2025-12-03", "-12.40"),
            ("2025-12-08", "-54.80"),
            ("2025-12-15", "-49.90"),
        ];
        assert_eq!(expected(charges(&groceries)), []);
    }
}
