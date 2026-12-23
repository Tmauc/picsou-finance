//! Internal transfer pairing (InternalTransferPairingService) and the passes that run once an
//! import has committed (ReceivedDividendClassifier).
//!
//! Two legs pair when they sit on two different owned accounts, carry the same currency and
//! exactly opposite amounts, and are booked at most [MAX_DAY_GAP] days apart. A pair is taken
//! only when each leg is the other's single candidate; a leg categorised by hand never takes part.
//! What a meal voucher account spends is no leg and no rival. A card payment is one only in front
//! of the top-up it pays for.
//!
//! The accounts a member shares take part too, or paying one's share into the joint account would
//! read as spending. A leg always gets the transfer category of the member who owns its account.

use std::collections::{BTreeSet, HashMap, HashSet};

use async_trait::async_trait;
use chrono::{DateTime, Days, NaiveDate, Utc};
use rust_decimal::Decimal;

use super::access;
use super::categorize::{self, TRANSFER_SLUG};
use super::model::{Account, AccountType, CategoryKind, Transaction, TransactionType};
use super::transactions;
use crate::budget::anomalies;
use crate::connectors::swile;
use crate::connectors::tricount::cash;
use crate::db::{AsDbHandle, Db, DbExec};
use crate::error::AppResult;

/// Matches the bank sync lookback: older rows were paired by an earlier sync.
pub const LOOKBACK_DAYS: u64 = 90;
/// The largest booking gap, in days, between the two legs of a transfer.
pub const MAX_DAY_GAP: u64 = 3;
/// Raw Trade Republic category of a trade row: its importer already pairs it.
const TRADING: &str = "TRADING";

/// Pairs the recent transfer legs of the member's visible accounts, categorises them
/// virement-interne in one transaction and returns the number of rows it recategorised.
/// A second run changes nothing: a leg already in a TRANSFER category keeps it.
///
/// Rows up to MAX_DAY_GAP days past either end of the lookback window are loaded only as
/// rivals that make a group ambiguous: a pair is taken only when both legs sit inside it.
pub async fn pair_recent(
    db: &Db,
    member_id: i64,
    today: NaiveDate,
    now: DateTime<Utc>,
) -> sqlx::Result<usize> {
    let from = today - Days::new(LOOKBACK_DAYS);
    pair_between(db, member_id, from, today, now).await
}

/// Pairs transfer legs across the member's full history up to `today`.
/// Used by manual recategorization so historical cross-bank transfers older than
/// [LOOKBACK_DAYS] are also matched.
pub async fn pair_all(
    db: &Db,
    member_id: i64,
    today: NaiveDate,
    now: DateTime<Utc>,
) -> sqlx::Result<usize> {
    let from = NaiveDate::from_ymd_opt(1970, 1, 1).unwrap_or(today);
    pair_between(db, member_id, from, today, now).await
}

async fn pair_between(
    db: &Db,
    member_id: i64,
    from: NaiveDate,
    to: NaiveDate,
    now: DateTime<Utc>,
) -> sqlx::Result<usize> {
    let mut tx = db.begin().await?;
    let joint: HashMap<i64, Joint> = access::joint_bank_accounts(&mut tx.as_handle(), member_id)
        .await?
        .into_iter()
        .map(|(account, holders)| (account.id, Joint::new(&account, holders)))
        .collect();
    let readable = access::readable_accounts(&mut tx.as_handle(), member_id).await?;
    let vouchers: HashSet<i64> = readable
        .iter()
        .filter(|a| a.provider.as_deref() == Some(swile::SOURCE))
        .map(|a| a.id)
        .collect();
    // Neither the cash wallet nor a withdrawal it took in is half of a transfer.
    let (wallet, withdrawn) = cash::converted(&mut tx.as_handle(), member_id).await?;
    // A loan repayment is budgeted as an expense, and peer loans book their own transfer.
    let owners: HashMap<i64, i64> = readable
        .into_iter()
        .filter(|a| {
            a.is_displayed()
                && Some(a.id) != wallet
                && (a.member_id == member_id || joint.contains_key(&a.id))
                && !matches!(a.account_type, AccountType::Loan | AccountType::PeerLoan)
        })
        .map(|a| (a.id, a.member_id))
        .collect();
    let account_ids: Vec<i64> = owners.keys().copied().collect();
    if account_ids.len() < 2 {
        return Ok(0);
    }
    let gap = Days::new(MAX_DAY_GAP);
    let mut legs: Vec<Transaction> =
        transactions::find_by_accounts_between(&mut tx, &account_ids, from - gap, to + gap)
            .await?
            .into_iter()
            .filter(|leg| {
                is_candidate(leg)
                    && !is_voucher_spending(leg, &vouchers)
                    && !withdrawn.contains(&leg.id)
            })
            .collect();
    let in_window = |leg: &Transaction| leg.date >= from && leg.date <= to;
    let mut paired: BTreeSet<usize> = unique_pairs(&legs)
        .into_iter()
        .filter(|&(debit, credit)| in_window(&legs[debit]) && in_window(&legs[credit]))
        .flat_map(|(debit, credit)| [debit, credit])
        .collect();
    if !joint.is_empty() {
        let mine = |leg: &Transaction| owners.get(&leg.account_id) == Some(&member_id);
        paired.extend(
            contributions(&legs, &joint)
                .into_iter()
                .chain(naming_a_joint_iban(&legs, &joint).filter(|&i| mine(&legs[i])))
                .filter(|&i| in_window(&legs[i])),
        );
    }
    if paired.is_empty() {
        return Ok(0);
    }
    let mut targets: HashMap<i64, i64> = HashMap::new();
    let paying: BTreeSet<i64> = paired
        .iter()
        .filter_map(|&i| owners.get(&legs[i].account_id).copied())
        .collect();
    for owner_id in paying {
        if let Some(target) = categorize::categories_by_slug_on(&mut tx.as_handle(), owner_id, now)
            .await?
            .remove(TRANSFER_SLUG)
            .filter(|c| c.kind == CategoryKind::Transfer)
        {
            targets.insert(owner_id, target.id);
        }
    }
    let current: Vec<i64> = paired.iter().filter_map(|&i| legs[i].category_id).collect();
    let already_transfer = transfer_category_ids(&mut tx, &current).await?;
    let mut changed = 0;
    for i in paired {
        let leg = &mut legs[i];
        if leg
            .category_id
            .is_some_and(|id| already_transfer.contains(&id))
        {
            continue;
        }
        let Some(target) = owners
            .get(&leg.account_id)
            .and_then(|owner| targets.get(owner))
        else {
            continue;
        };
        leg.category_id = Some(*target);
        leg.ai_suggested_category_id = None;
        leg.ai_confidence = None;
        transactions::update(&mut tx, leg).await?;
        changed += 1;
    }
    tx.commit().await?;
    Ok(changed)
}

/// Indices of the (debit, credit) pairs in which each leg is the other's only candidate. Every
/// cash leg counts as a candidate, a manual, typed or same-account one included, so it makes a
/// group ambiguous; the pair is then taken only when both legs are pairable and sit on two
/// different accounts.
fn unique_pairs(legs: &[Transaction]) -> Vec<(usize, usize)> {
    let mut credits_by_key: HashMap<(String, Decimal), Vec<usize>> = HashMap::new();
    for (i, leg) in legs.iter().enumerate() {
        if leg.amount > Decimal::ZERO {
            credits_by_key.entry(key(leg)).or_default().push(i);
        }
    }
    let mut candidates_by_debit: Vec<(usize, Vec<usize>)> = Vec::new();
    let mut debit_count_by_credit: HashMap<usize, usize> = HashMap::new();
    for (debit, leg) in legs.iter().enumerate() {
        if leg.amount >= Decimal::ZERO {
            continue;
        }
        let candidates: Vec<usize> = credits_by_key
            .get(&key(leg))
            .into_iter()
            .flatten()
            .copied()
            .filter(|&credit| {
                (leg.date - legs[credit].date).num_days().unsigned_abs() <= MAX_DAY_GAP
                    && may_fund(leg, &legs[credit])
            })
            .collect();
        for &credit in &candidates {
            *debit_count_by_credit.entry(credit).or_default() += 1;
        }
        candidates_by_debit.push((debit, candidates));
    }
    candidates_by_debit
        .into_iter()
        .filter_map(|(debit, candidates)| match candidates[..] {
            [credit] => Some((debit, credit)),
            _ => None,
        })
        .filter(|&(debit, credit)| {
            debit_count_by_credit[&credit] == 1
                && is_pairable(&legs[debit])
                && is_pairable(&legs[credit])
                && legs[debit].account_id != legs[credit].account_id
        })
        .collect()
}

/// What pairing knows of a joint account.
struct Joint {
    holders: usize,
    /// Normalized, None when the bank gave none.
    iban: Option<String>,
}

impl Joint {
    /// The shortest IBAN there is (Norway): less could be in a label by chance.
    const MIN_IBAN: usize = 15;

    fn new(account: &Account, holders: usize) -> Self {
        Self {
            holders,
            iban: account
                .iban
                .as_deref()
                .map(access::normalize_iban)
                .filter(|iban| iban.len() >= Self::MIN_IBAN),
        }
    }
}

/// Partners who pay the same sum into the joint account within a few days: each one sees a single
/// debit of theirs and as many credits as there are partners, which no single pair explains. All
/// the credits are contributions when they sit on one joint account, no more of them than holders,
/// and every debit facing them left another account, no more of those than credits.
fn contributions(legs: &[Transaction], joint: &HashMap<i64, Joint>) -> Vec<usize> {
    let mut by_key: HashMap<(String, Decimal), Vec<usize>> = HashMap::new();
    for (i, leg) in legs.iter().enumerate() {
        by_key.entry(key(leg)).or_default().push(i);
    }
    let mut out = Vec::new();
    for mut group in by_key.into_values() {
        group.sort_by_key(|&i| legs[i].date);
        // Further apart than the gap, two rows have nothing to do with each other.
        for near in group.chunk_by(|&a, &b| {
            (legs[b].date - legs[a].date).num_days().unsigned_abs() <= MAX_DAY_GAP
        }) {
            let (credits, mut debits): (Vec<usize>, Vec<usize>) =
                near.iter().partition(|&&i| legs[i].amount > Decimal::ZERO);
            debits.retain(|&i| credits.iter().all(|&c| may_fund(&legs[i], &legs[c])));
            let Some(pot) = credits.first().map(|&i| legs[i].account_id) else {
                continue;
            };
            let holders = joint.get(&pot).map_or(0, |j| j.holders);
            if !debits.is_empty()
                && debits.len() <= credits.len()
                && credits.len() <= holders
                && credits.iter().all(|&i| legs[i].account_id == pot)
                && debits
                    .iter()
                    .all(|&i| legs[i].account_id != pot && is_pairable(&legs[i]))
            {
                out.extend(
                    credits
                        .iter()
                        .chain(&debits)
                        .copied()
                        .filter(|&i| is_pairable(&legs[i])),
                );
            }
        }
    }
    out
}

/// The rows whose label gives the IBAN of another of the joint accounts: the bank says where the
/// money went, whether the other leg is there or not.
fn naming_a_joint_iban<'a>(
    legs: &'a [Transaction],
    joint: &'a HashMap<i64, Joint>,
) -> impl Iterator<Item = usize> + 'a {
    legs.iter().enumerate().filter_map(|(i, leg)| {
        let label = access::normalize_iban(&format!(
            "{} {}",
            leg.description,
            leg.counterparty.as_deref().unwrap_or_default()
        ));
        let named = joint.iter().any(|(id, account)| {
            *id != leg.account_id
                && account
                    .iban
                    .as_deref()
                    .is_some_and(|iban| label.contains(iban))
        });
        let paid_by_card = leg.amount < Decimal::ZERO && anomalies::is_card_payment(leg);
        (named && !paid_by_card && is_pairable(leg)).then_some(i)
    })
}

/// Upper-cased currency and absolute amount; Decimal equality and hashing ignore the scale, so
/// -100.00 and 100 share a key as with Java's stripTrailingZeros.
fn key(tx: &Transaction) -> (String, Decimal) {
    (tx.native_currency.to_uppercase(), tx.amount.abs())
}

/// Any leg that could be the other side of a transfer. Budget-neutral rows and Trade Republic
/// TRADING rows are left out: their importer already pairs them.
fn is_candidate(tx: &Transaction) -> bool {
    !tx.amount.is_zero()
        && !tx.budget_neutral
        && !tx
            .category
            .as_deref()
            .is_some_and(|c| java_equals_ignore_case(c, TRADING))
}

/// Meal vouchers are spent, never moved to another account.
fn is_voucher_spending(tx: &Transaction, vouchers: &HashSet<i64>) -> bool {
    tx.amount < Decimal::ZERO && vouchers.contains(&tx.account_id)
}

/// Whether the money of this debit can be that of this credit: a card payment only tops up.
fn may_fund(debit: &Transaction, credit: &Transaction) -> bool {
    !anomalies::is_card_payment(debit)
        || categorize::is_card_topup(
            &credit
                .merchant_label
                .as_deref()
                .unwrap_or_default()
                .to_lowercase(),
            &credit.description.to_lowercase(),
        )
}

/// Uncategorised or auto-categorised cash legs. A hand-entered row saved with a category before
/// category_manual existed carries the user's choice all the same; a trade leg is not a transfer.
fn is_pairable(tx: &Transaction) -> bool {
    !(tx.category_manual || (tx.is_manual && tx.category_id.is_some()))
        && matches!(
            tx.tx_type,
            None | Some(TransactionType::Deposit) | Some(TransactionType::Withdrawal)
        )
}

/// String.equalsIgnoreCase: char by char, equal after upper-casing or after lower-casing the
/// upper case (the Kelvin sign matches "k", the dotless i matches "I").
fn java_equals_ignore_case(a: &str, b: &str) -> bool {
    a.chars().count() == b.chars().count()
        && a.chars().zip(b.chars()).all(|(x, y)| {
            x == y
                || x.to_uppercase().eq(y.to_uppercase())
                || x.to_uppercase()
                    .flat_map(char::to_lowercase)
                    .eq(y.to_uppercase().flat_map(char::to_lowercase))
        })
}

/// Which of the categories are of kind TRANSFER, whoever owns them.
pub(crate) async fn transfer_category_ids<'e>(
    db: impl DbExec<'e>,
    ids: &[i64],
) -> sqlx::Result<HashSet<i64>> {
    let found: Vec<i64> = crate::db::query_scalar(
        "SELECT id FROM category WHERE id = ANY($1) AND kind::text = 'TRANSFER'",
    )
    .bind(ids)
    .fetch_all(db)
    .await?;
    Ok(found.into_iter().collect())
}

/// DividendReceiptService.classifyRecent, owned by the dividend track.
#[async_trait]
pub trait DividendClassifier: Send + Sync {
    /// Classifies the member's recent cash credits that match a dividend; returns how many changed.
    async fn classify_recent(
        &self,
        db: &Db,
        member_id: i64,
        today: NaiveDate,
        now: DateTime<Utc>,
    ) -> AppResult<usize>;
}

/// The classifier when the dividend feature is absent: classifies nothing.
pub struct NoDividendClassifier;

#[async_trait]
impl DividendClassifier for NoDividendClassifier {
    async fn classify_recent(
        &self,
        _db: &Db,
        _member_id: i64,
        _today: NaiveDate,
        _now: DateTime<Utc>,
    ) -> AppResult<usize> {
        Ok(0)
    }
}

/// ReceivedDividendClassifier.afterImport: classifies dividends, leaves PayPal copies out of the
/// budget, then pairs transfers, so neither a recognised dividend nor a copy is ever paired; the
/// PayPal pass runs again after, so a PayPal row pairing just took gives its copy back at once.
/// Best effort: each pass is isolated, and a failure, its commit included, is logged and never
/// reaches the caller.
pub async fn after_import(
    db: &Db,
    classifier: &dyn DividendClassifier,
    member_id: i64,
    today: NaiveDate,
    now: DateTime<Utc>,
) {
    if let Err(e) = classifier.classify_recent(db, member_id, today, now).await {
        tracing::error!("Dividend classification failed for member {member_id}: {e}");
    }
    if let Err(e) = super::paypal::leave_paypal_copies_out_of_budget(db, member_id, today).await {
        tracing::error!("PayPal copy detection failed for member {member_id}: {e}");
    }
    if let Err(e) = pair_recent(db, member_id, today, now).await {
        tracing::error!("Internal transfer pairing failed for member {member_id}: {e}");
    }
    if let Err(e) = super::paypal::leave_paypal_copies_out_of_budget(db, member_id, today).await {
        tracing::error!("PayPal copy detection failed for member {member_id}: {e}");
    }
}
