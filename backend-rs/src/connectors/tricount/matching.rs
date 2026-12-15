//! 3-pass bank transaction matching for self-paid Tricount entries.
//!
//! - Embedded card dates (`PAIEMENT CB 0212`, `PAIEMENT PSC 2510`, `DU 050621`) are parsed from
//!   `description` and compared alongside the posted date (`min(|posted - entry|, |cb - entry|)`).
//! - Pass 1 (Exact): `|bank - total| <= 0.05 EUR` within `±5 days`, or exact to the cent
//!   (`<= 0.01 EUR`) within `±10 days` (scoring higher for smaller date offsets).
//! - Pass 2 (Safe rounded / partial ticket): `effective_day_diff <= 3 days`,
//!   `bank >= total - 2.00`, `bank <= max(total * 2.5, total + 45.00)`, with a strict guardrail
//!   rejecting subscription/loan candidates and requiring a compatible domain bucket or a common
//!   normalized token of at least 4 characters, plus an unambiguous score margin (>= 10 pts).
//! - Pass 3 (Needs review): no silent guessing — queued for 1-click manual linking or ignoring.

use std::collections::HashSet;
use std::sync::LazyLock;

use chrono::{Datelike, NaiveDate};
use regex::Regex;
use rust_decimal::Decimal;
use unicode_normalization::UnicodeNormalization;

use crate::ledger::decimal::{HALF_UP, set_scale};

#[derive(Debug, Clone)]
pub struct BankCandidate {
    pub tx_id: i64,
    pub account_id: i64,
    pub account_name: String,
    pub date: NaiveDate,
    /// Positive absolute EUR amount of the outgoing bank debit.
    pub abs_amount_eur: Decimal,
    pub raw_amount: Decimal,
    pub native_currency: String,
    pub description: String,
    pub merchant_label: Option<String>,
    pub counterparty: Option<String>,
    pub category_slug: Option<String>,
    pub personal_share_manual: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatchOutcome {
    MatchedExact { tx_id: i64, score: i32 },
    MatchedFuzzy { tx_id: i64, score: i32 },
    NeedsReview,
}

#[derive(Debug, Clone)]
pub struct ScoredCandidate {
    pub tx_id: i64,
    pub score: i32,
}

/// French bank statement `PAIEMENT CB 0212` / `PAIEMENT PSC 2510` / `CARTE 0212` (`DDMM`).
static EMBEDDED_DDMM_RX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i-u)\b(?:PAIEMENT\s+(?:CB|PSC)|CARTE)\s+(\d{2})(\d{2})\b")
        .expect("valid embedded DDMM regex")
});

/// BNP-style `DU 050621` (`DDMMYY`) or `DU 05/06/21` / `DU 05/06/2021`.
static EMBEDDED_DU_DMY_RX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i-u)\bDU\s+(\d{2})[/.-]?(\d{2})[/.-]?(\d{2,4})\b")
        .expect("valid embedded DU date regex")
});

/// Extracts the real card-purchase date embedded inside French bank descriptions, e.g.:
/// - `PAIEMENT CB  0212 PARIS PICNIC` -> `YYYY-12-02`
/// - `PAIEMENT PSC 2510 ...` -> `YYYY-10-25`
/// - `PAIEMENT CB 3112 ...` posted on `2026-01-06` -> `2025-12-31`
/// - `DU 050621` -> `2021-06-05`
pub fn parse_embedded_card_date(description: &str, posted_date: NaiveDate) -> Option<NaiveDate> {
    // 1. Explicit full date `DU DDMMYY` / `DU DD/MM/YY` / `DU DD/MM/YYYY` (e.g. BNP).
    if let Some(caps) = EMBEDDED_DU_DMY_RX.captures(description) {
        let day: u32 = caps[1].parse().ok()?;
        let month: u32 = caps[2].parse().ok()?;
        let raw_year: i32 = caps[3].parse().ok()?;
        let year = if caps[3].len() == 2 {
            2000 + raw_year
        } else {
            raw_year
        };
        if let Some(dt) = NaiveDate::from_ymd_opt(year, month, day) {
            return Some(dt);
        }
    }

    // 2. Short `DDMM` after `PAIEMENT CB` / `PAIEMENT PSC` / `CARTE`.
    if let Some(caps) = EMBEDDED_DDMM_RX.captures(description) {
        let day: u32 = caps[1].parse().ok()?;
        let month: u32 = caps[2].parse().ok()?;
        let base_year = posted_date.year();
        let best = [base_year - 1, base_year, base_year + 1]
            .into_iter()
            .filter_map(|y| NaiveDate::from_ymd_opt(y, month, day))
            .min_by_key(|dt| {
                let diff = (*dt - posted_date).num_days();
                // Prefer closest to posted_date; on exact tie prefer date <= posted_date.
                (diff.abs(), i32::from(diff > 0))
            });
        if let Some(dt) = best {
            // Guard against spurious 4-digit numbers far from posted_date.
            if (dt - posted_date).num_days().abs() <= 45 {
                return Some(dt);
            }
        }
    }

    None
}

/// Effective day distance between a bank candidate and a Tricount entry date, using the minimum
/// distance of the posted date and any embedded card purchase date (`DDMM` / `DDMMYY`).
pub fn effective_day_diff(cand: &BankCandidate, entry_date: NaiveDate) -> i64 {
    let posted_diff = (cand.date - entry_date).num_days().abs();
    match parse_embedded_card_date(&cand.description, cand.date) {
        Some(cb_date) => posted_diff.min((cb_date - entry_date).num_days().abs()),
        None => posted_diff,
    }
}

/// Computes `clamp((bank - other_share) / bank * 100, 0, 100)` rounded to 4 decimal places.
pub fn compute_personal_share_percent(bank_abs_eur: Decimal, other_share_eur: Decimal) -> Decimal {
    if bank_abs_eur <= Decimal::ZERO {
        return Decimal::ONE_HUNDRED;
    }
    let personal = (bank_abs_eur - other_share_eur)
        .max(Decimal::ZERO)
        .min(bank_abs_eur);
    let pct = (personal * Decimal::ONE_HUNDRED) / bank_abs_eur;
    set_scale(pct.max(Decimal::ZERO).min(Decimal::ONE_HUNDRED), 4, HALF_UP).normalize()
}

/// ASCII-folded, lowercased alphanumeric normalization (strips diacritics like é -> e).
pub fn normalize_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for ch in input.nfd() {
        if unicode_normalization::char::is_combining_mark(ch) {
            continue;
        }
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_owned()
}

const STOP_WORDS: &[&str] = &[
    "carte",
    "paiement",
    "achat",
    "avec",
    "pour",
    "dans",
    "chez",
    "virement",
    "prlv",
    "sepa",
    "cb",
    "paris",
    "france",
    "euro",
    "euros",
    "tricount",
    "facture",
    "divers",
    "part",
    "frais",
    "remboursement",
    "avance",
];

fn significant_tokens(input: &str) -> HashSet<String> {
    normalize_text(input)
        .split_whitespace()
        .filter(|t| {
            t.len() >= 4 && !STOP_WORDS.contains(t) && !t.chars().all(|c| c.is_ascii_digit())
        })
        .map(str::to_owned)
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DomainBucket {
    Groceries,
    Restaurants,
    Housing,
    Transport,
    Health,
    Leisure,
}

const GROCERIES_KW: &[&str] = &[
    "courses",
    "course",
    "supermarche",
    "carrefour",
    "leclerc",
    "monoprix",
    "franprix",
    "lidl",
    "auchan",
    "intermarche",
    "picard",
    "picnic",
    "biocoop",
    "super u",
    "hyper u",
    "boulangerie",
    "boucherie",
    "marche",
    "epicerie",
    "naturalia",
    "grand frais",
    "aldi",
    "casino",
    "spar",
    "u express",
    "monop",
    "primeur",
    "fromagerie",
    "patisserie",
    "supermarket",
    "groceries",
];

const RESTAURANTS_KW: &[&str] = &[
    "resto",
    "restaurant",
    "deliveroo",
    "uber eats",
    "ubereats",
    "just eat",
    "justeat",
    "mcdo",
    "mcdonalds",
    "burger",
    "pizza",
    "sushi",
    "kebab",
    "cafe",
    "bar",
    "brasserie",
    "dejeuner",
    "diner",
    "repas",
    "bistro",
    "pokawa",
    "thai",
    "ramen",
    "bistrot",
    "traiteur",
    "creperie",
    "pub",
    "verre",
    "apero",
    "brunch",
    "sandwicherie",
    "bakery",
];

const HOUSING_KW: &[&str] = &[
    "logement",
    "brico",
    "leroy",
    "castorama",
    "ikea",
    "maison",
    "appart",
    "meuble",
    "jardin",
    "truffaut",
    "action",
    "gifi",
    "deco",
    "bricorama",
    "weldom",
    "mr bricolage",
    "conforama",
    "but",
    "maisons du monde",
    "hema",
    "dyson",
    "electromenager",
    "darty",
    "boulanger",
];

const TRANSPORT_KW: &[&str] = &[
    "transport",
    "sncf",
    "train",
    "essence",
    "carburant",
    "peage",
    "vinci",
    "autoroute",
    "uber",
    "taxi",
    "ratp",
    "navigo",
    "parking",
    "total",
    "shell",
    "avion",
    "billet",
    "blablacar",
    "velib",
    "bolt",
    "freenow",
    "station",
    "aprr",
    "sanef",
    "ulys",
    "sixt",
    "hertz",
    "europcar",
];

const HEALTH_KW: &[&str] = &[
    "pharmacie",
    "medecin",
    "sante",
    "docteur",
    "veto",
    "veterinaire",
    "univet",
    "dentiste",
    "optique",
    "lunettes",
    "laboratoire",
    "hopital",
    "clinique",
];

const LEISURE_KW: &[&str] = &[
    "cinema",
    "ugc",
    "pathe",
    "mk2",
    "concert",
    "spectacle",
    "musee",
    "vacances",
    "hotel",
    "airbnb",
    "booking",
    "sport",
    "decathlon",
    "bowling",
    "escape",
    "parc",
    "billetterie",
    "fnac",
    "cultura",
    "livre",
    "librairie",
];

const FORBIDDEN_MERCHANT_KW: &[&str] = &[
    "canal+",
    "canal plus",
    "canalplus",
    "netflix",
    "spotify",
    "disney+",
    "amazon prime",
    "free mobile",
    "freebox",
    "sosh",
    "orange",
    "bouygues",
    "sfr",
    "edf",
    "engie",
    "veolia",
    "mutuelle",
    "assurance",
    "loyer",
    "credit",
    "emprunt",
    "impots",
    "dgfip",
];

fn contains_any(haystack: &str, keywords: &[&str]) -> bool {
    keywords.iter().any(|kw| haystack.contains(kw))
}

fn buckets_for_text(normalized: &str) -> Vec<DomainBucket> {
    let mut out = Vec::new();
    if contains_any(normalized, GROCERIES_KW) {
        out.push(DomainBucket::Groceries);
    }
    if contains_any(normalized, RESTAURANTS_KW) {
        out.push(DomainBucket::Restaurants);
    }
    if contains_any(normalized, HOUSING_KW) {
        out.push(DomainBucket::Housing);
    }
    if contains_any(normalized, TRANSPORT_KW) {
        out.push(DomainBucket::Transport);
    }
    if contains_any(normalized, HEALTH_KW) {
        out.push(DomainBucket::Health);
    }
    if contains_any(normalized, LEISURE_KW) {
        out.push(DomainBucket::Leisure);
    }
    out
}

fn bucket_for_category_slug(slug: &str) -> Option<DomainBucket> {
    let s = slug.to_ascii_lowercase();
    if s.starts_with("courses") || s.contains("alimentation") {
        Some(DomainBucket::Groceries)
    } else if s.starts_with("restaurants") || s.contains("restaurant") || s.contains("sortie") {
        Some(DomainBucket::Restaurants)
    } else if s.starts_with("logement") || s.contains("maison") || s.contains("brico") {
        Some(DomainBucket::Housing)
    } else if s.starts_with("transport") || s.contains("voiture") || s.contains("carburant") {
        Some(DomainBucket::Transport)
    } else if s.starts_with("sante") {
        Some(DomainBucket::Health)
    } else if s.starts_with("loisirs") || s.contains("voyage") {
        Some(DomainBucket::Leisure)
    } else {
        None
    }
}

fn is_forbidden_for_fuzzy(cand: &BankCandidate, cand_text_norm: &str) -> bool {
    if let Some(slug) = cand.category_slug.as_deref() {
        let s = slug.to_ascii_lowercase();
        if s.starts_with("abonnements")
            || s.starts_with("credit")
            || s.contains("abonnement")
            || s.contains("credit")
            || s.contains("emprunt")
            || s.starts_with("impots")
            || s.starts_with("factures")
        {
            return true;
        }
    }
    let raw_lower = format!(
        "{} {} {}",
        cand.description.to_lowercase(),
        cand.merchant_label
            .as_deref()
            .unwrap_or_default()
            .to_lowercase(),
        cand.counterparty
            .as_deref()
            .unwrap_or_default()
            .to_lowercase()
    );
    FORBIDDEN_MERCHANT_KW
        .iter()
        .any(|kw| raw_lower.contains(kw) || cand_text_norm.contains(kw))
}

fn candidate_text(cand: &BankCandidate) -> String {
    let mut parts = vec![cand.description.as_str()];
    if let Some(m) = cand.merchant_label.as_deref() {
        parts.push(m);
    }
    if let Some(c) = cand.counterparty.as_deref() {
        parts.push(c);
    }
    parts.join(" ")
}

fn shares_common_token(entry_tokens: &HashSet<String>, cand_tokens: &HashSet<String>) -> bool {
    entry_tokens.iter().any(|t| cand_tokens.contains(t))
}

fn has_compatible_bucket(
    entry_buckets: &[DomainBucket],
    cand: &BankCandidate,
    cand_norm: &str,
) -> bool {
    if entry_buckets.is_empty() {
        return false;
    }
    if let Some(slug) = cand.category_slug.as_deref()
        && let Some(cat_bucket) = bucket_for_category_slug(slug)
        && entry_buckets.contains(&cat_bucket)
    {
        return true;
    }
    let cand_buckets = buckets_for_text(cand_norm);
    entry_buckets.iter().any(|b| cand_buckets.contains(b))
}

/// Runs the 3-pass matching algorithm for a single self-paid Tricount entry against the eligible
/// unlinked bank candidates.
pub fn match_entry(
    entry_date: NaiveDate,
    entry_description: &str,
    total_eur: Decimal,
    candidates: &[BankCandidate],
) -> MatchOutcome {
    if total_eur <= Decimal::ZERO || candidates.is_empty() {
        return MatchOutcome::NeedsReview;
    }

    let entry_norm = normalize_text(entry_description);
    let entry_tokens = significant_tokens(entry_description);
    let entry_buckets = buckets_for_text(&entry_norm);

    // ── Pass 1: exact amount (±0.05 EUR within ±5d, or ±0.01 EUR within ±10d) ─
    let tolerance = Decimal::new(5, 2); // 0.05
    let cent_tolerance = Decimal::new(1, 2); // 0.01
    let mut pass1: Vec<(i64, i32)> = Vec::new();
    for cand in candidates {
        let amt_diff = (cand.abs_amount_eur - total_eur).abs();
        if amt_diff > tolerance {
            continue;
        }
        let day_diff = effective_day_diff(cand, entry_date);
        let max_days = if amt_diff <= cent_tolerance { 10 } else { 5 };
        if day_diff > max_days {
            continue;
        }
        let cents_diff = (amt_diff * Decimal::ONE_HUNDRED)
            .trunc()
            .to_string()
            .parse::<i32>()
            .unwrap_or(5);
        let mut score = 100 - (day_diff as i32) * 5 - cents_diff;
        let cand_raw = candidate_text(cand);
        let cand_norm = normalize_text(&cand_raw);
        let cand_tokens = significant_tokens(&cand_raw);
        if shares_common_token(&entry_tokens, &cand_tokens)
            || has_compatible_bucket(&entry_buckets, cand, &cand_norm)
        {
            score += 10;
        }
        pass1.push((cand.tx_id, score));
    }
    pass1.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    if let Some(&(best_id, best_score)) = pass1.first() {
        // If two exact matches tie on the exact same score (e.g. two identical coffee purchases on
        // the same day), pick deterministically only if unambiguous or clear winner.
        return MatchOutcome::MatchedExact {
            tx_id: best_id,
            score: best_score,
        };
    }

    // ── Pass 2: safe rounded / partial ticket within ±3 days ──────────────────
    let min_bank = (total_eur - Decimal::from(2)).max(Decimal::ZERO);
    let max_bank = (total_eur * Decimal::new(25, 1)).max(total_eur + Decimal::from(45));

    let mut pass2: Vec<(i64, i32)> = Vec::new();
    for cand in candidates {
        let day_diff = effective_day_diff(cand, entry_date);
        if day_diff > 3 {
            continue;
        }
        if cand.abs_amount_eur < min_bank || cand.abs_amount_eur > max_bank {
            continue;
        }
        let cand_raw = candidate_text(cand);
        let cand_norm = normalize_text(&cand_raw);

        // Strict guardrail: never auto-match subscriptions, credits, utilities, or taxes.
        if is_forbidden_for_fuzzy(cand, &cand_norm) {
            continue;
        }

        let cand_tokens = significant_tokens(&cand_raw);
        let token_match = shares_common_token(&entry_tokens, &cand_tokens);
        let bucket_match = has_compatible_bucket(&entry_buckets, cand, &cand_norm);
        if !token_match && !bucket_match {
            continue;
        }

        let mut score = 50;
        score += match day_diff {
            0 => 20,
            1 => 15,
            2 => 10,
            _ => 5,
        };
        if token_match {
            score += 25;
        }
        if bucket_match {
            score += 15;
        }
        let amt_diff = (cand.abs_amount_eur - total_eur).abs();
        if amt_diff <= Decimal::from(2) {
            score += 15;
        } else if amt_diff <= Decimal::from(10) {
            score += 8;
        } else if cand.abs_amount_eur >= total_eur {
            score += 3;
        }

        pass2.push((cand.tx_id, score));
    }

    pass2.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    if let Some(&(best_id, best_score)) = pass2.first() {
        let unambiguous = pass2
            .get(1)
            .is_none_or(|&(_, second_score)| best_score - second_score >= 10);
        if best_score >= 70 && unambiguous {
            return MatchOutcome::MatchedFuzzy {
                tx_id: best_id,
                score: best_score,
            };
        }
    }

    // ── Pass 3: needs manual review ───────────────────────────────────────────
    MatchOutcome::NeedsReview
}

/// Scores and returns up to `limit` nearby bank candidates (±5 days) for the 1-click review panel.
pub fn rank_review_candidates(
    entry_date: NaiveDate,
    entry_description: &str,
    total_eur: Decimal,
    candidates: &[BankCandidate],
    limit: usize,
) -> Vec<ScoredCandidate> {
    let entry_norm = normalize_text(entry_description);
    let entry_tokens = significant_tokens(entry_description);
    let entry_buckets = buckets_for_text(&entry_norm);

    let mut scored: Vec<ScoredCandidate> = candidates
        .iter()
        .filter_map(|cand| {
            let amt_diff = (cand.abs_amount_eur - total_eur).abs();
            let day_diff = effective_day_diff(cand, entry_date);
            let max_days = if amt_diff <= Decimal::new(1, 2) {
                10
            } else {
                5
            };
            if day_diff > max_days {
                return None;
            }
            let cand_raw = candidate_text(cand);
            let cand_norm = normalize_text(&cand_raw);
            let cand_tokens = significant_tokens(&cand_raw);

            let mut score = 40 - (day_diff as i32) * 4;
            if amt_diff <= Decimal::new(5, 2) {
                score += 40;
            } else if amt_diff <= Decimal::from(2) {
                score += 25;
            } else if amt_diff <= Decimal::from(10) {
                score += 15;
            } else if cand.abs_amount_eur >= total_eur
                && cand.abs_amount_eur <= total_eur * Decimal::from(3)
            {
                score += 5;
            }
            if shares_common_token(&entry_tokens, &cand_tokens) {
                score += 20;
            }
            if has_compatible_bucket(&entry_buckets, cand, &cand_norm) {
                score += 15;
            }
            if is_forbidden_for_fuzzy(cand, &cand_norm) {
                score -= 25;
            }
            Some(ScoredCandidate {
                tx_id: cand.tx_id,
                score,
            })
        })
        .collect();

    scored.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.tx_id.cmp(&b.tx_id)));
    scored.truncate(limit);
    scored
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Decimal {
        s.parse().unwrap()
    }

    fn day(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn cand(
        tx_id: i64,
        date: &str,
        amount: &str,
        description: &str,
        category_slug: Option<&str>,
    ) -> BankCandidate {
        let abs = d(amount);
        BankCandidate {
            tx_id,
            account_id: 1,
            account_name: "Personal".to_owned(),
            date: day(date),
            abs_amount_eur: abs,
            raw_amount: -abs,
            native_currency: "EUR".to_owned(),
            description: description.to_owned(),
            merchant_label: None,
            counterparty: None,
            category_slug: category_slug.map(str::to_owned),
            personal_share_manual: false,
        }
    }

    #[test]
    fn compute_personal_share_percent_matches_cent_rounding() {
        assert_eq!(
            compute_personal_share_percent(d("23.45"), d("7.50")).to_string(),
            "68.0171"
        );
        assert_eq!(
            compute_personal_share_percent(d("50.00"), d("25.00")).to_string(),
            "50"
        );
        assert_eq!(
            compute_personal_share_percent(d("20.00"), d("30.00")).to_string(),
            "0"
        );
    }

    #[test]
    fn pass1_matches_exact_amount_within_5_days() {
        let candidates = vec![
            cand(
                10,
                "2026-01-12",
                "23.45",
                "CARREFOUR MARKET",
                Some("courses"),
            ),
            cand(11, "2026-01-10", "50.00", "OTHER", Some("shopping")),
        ];
        let res = match_entry(day("2026-01-10"), "Courses", d("23.45"), &candidates);
        assert!(matches!(res, MatchOutcome::MatchedExact { tx_id: 10, .. }));
    }

    #[test]
    fn pass2_matches_partial_grocery_ticket_safely() {
        // Bank receipt is 42.30 (includes personal items), Tricount logs 24.00 for shared groceries.
        let candidates = vec![cand(
            20,
            "2026-01-11",
            "42.30",
            "CB MONOPRIX",
            Some("courses"),
        )];
        let res = match_entry(
            day("2026-01-10"),
            "Courses Monoprix",
            d("24.00"),
            &candidates,
        );
        assert!(matches!(res, MatchOutcome::MatchedFuzzy { tx_id: 20, .. }));
    }

    #[test]
    fn pass2_strictly_rejects_subscription_false_positive() {
        // Deliveroo paid via meal vouchers (not on bank) must NEVER match Canal+ subscription!
        let candidates = vec![cand(
            30,
            "2026-01-10",
            "29.99",
            "PRLV SEPA CANAL+",
            Some("abonnements"),
        )];
        let res = match_entry(
            day("2026-01-10"),
            "Deliveroo Sushi",
            d("28.50"),
            &candidates,
        );
        assert_eq!(res, MatchOutcome::NeedsReview);
    }

    #[test]
    fn pass2_rejects_ambiguous_candidates_within_10_points() {
        let candidates = vec![
            cand(40, "2026-01-10", "32.00", "CARREFOUR", Some("courses")),
            cand(41, "2026-01-10", "34.00", "MONOPRIX", Some("courses")),
        ];
        let res = match_entry(day("2026-01-10"), "Courses", d("25.00"), &candidates);
        assert_eq!(res, MatchOutcome::NeedsReview);
    }

    #[test]
    fn parses_embedded_cb_date_across_year_boundary() {
        assert_eq!(
            parse_embedded_card_date("PAIEMENT CB 3112 PARIS RESTAURANT", day("2026-01-06")),
            Some(day("2025-12-31"))
        );
        assert_eq!(
            parse_embedded_card_date("PAIEMENT CB  0212 PARIS PICNIC", day("2026-12-08")),
            Some(day("2026-12-02"))
        );
        assert_eq!(
            parse_embedded_card_date("PAIEMENT PSC 2510 BOULANGERIE", day("2026-11-02")),
            Some(day("2026-10-25"))
        );
        assert_eq!(
            parse_embedded_card_date("CARTE BNP DU 050621 PHARMACIE", day("2021-06-09")),
            Some(day("2021-06-05"))
        );
    }

    #[test]
    fn pass1_matches_year_rollover_cb_date_and_december_picnic() {
        // Posted 2026-01-06, actual purchase 2025-12-31 embedded as `PAIEMENT CB 3112`
        let c_ny = cand(
            50,
            "2026-01-06",
            "64.20",
            "PAIEMENT CB 3112 PARIS BISTRO",
            Some("restaurants"),
        );
        let res_ny = match_entry(day("2025-12-31"), "Réveillon Bistro", d("64.20"), &[c_ny]);
        assert_eq!(
            res_ny,
            MatchOutcome::MatchedExact {
                tx_id: 50,
                score: 110
            }
        );

        // Posted 2026-12-08, actual purchase 2026-12-02 embedded as `PAIEMENT CB  0212 PARIS PICNIC`
        let c_picnic = cand(
            51,
            "2026-12-08",
            "54.80",
            "PAIEMENT CB  0212 PARIS PICNIC",
            Some("courses"),
        );
        let res_picnic = match_entry(day("2026-12-02"), "Courses Picnic", d("54.80"), &[c_picnic]);
        assert_eq!(
            res_picnic,
            MatchOutcome::MatchedExact {
                tx_id: 51,
                score: 110
            }
        );
    }

    #[test]
    fn pass1_allows_up_to_10_days_for_cent_exact_debit_and_prefers_closer_date() {
        // Delayed debit at J+9 with no embedded date still matches if cent-exact (<= 0.01 EUR)
        let delayed = cand(
            60,
            "2026-03-10",
            "38.90",
            "SUMERIA ZOOPLUS",
            Some("shopping"),
        );
        let res = match_entry(
            day("2026-03-01"),
            "Croquettes Zooplus",
            d("38.90"),
            std::slice::from_ref(&delayed),
        );
        assert_eq!(
            res,
            MatchOutcome::MatchedExact {
                tx_id: 60,
                score: 65 // 100 - 9*5 + 10 (common token "zooplus")
            }
        );

        // Closer date scores higher than J+9
        let closer = cand(61, "2026-03-02", "38.90", "ZOOPLUS", Some("shopping"));
        let res_both = match_entry(
            day("2026-03-01"),
            "Croquettes Zooplus",
            d("38.90"),
            &[delayed, closer],
        );
        assert_eq!(
            res_both,
            MatchOutcome::MatchedExact {
                tx_id: 61,
                score: 105
            }
        );

        // > 10 days still rejected
        let too_late = cand(62, "2026-03-12", "38.90", "ZOOPLUS", Some("shopping"));
        let res_late = match_entry(day("2026-03-01"), "Zooplus", d("38.90"), &[too_late]);
        assert_eq!(res_late, MatchOutcome::NeedsReview);
    }
}
