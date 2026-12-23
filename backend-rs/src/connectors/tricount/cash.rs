//! The « Liquide » cash wallet: a hand-kept account, left out of the net worth, that each cash
//! withdrawal of the member's own accounts credits and each cash expense debits.
//!
//! [reconcile] derives everything from the current bank rows, hand-entered rows and Tricount
//! links, so running it twice changes nothing. See `docs/features/cash-wallet.md`.

use std::collections::{BTreeMap, HashMap, HashSet};

use axum::extract::State;
use axum::http::StatusCode;
use chrono::{Days, NaiveDate};
use rust_decimal::Decimal;
use serde::Deserialize;

use super::{
    Leg, link_rows, load_legs, load_member_entry, require_self_paid, set_links, set_personal_share,
    share_of_legs,
};
use crate::AppState;
use crate::auth::Auth;
use crate::budget::anomalies;
use crate::db::{self, AsDbHandle, DbExec, DbFromRow, DbTx};
use crate::error::{AppError, AppResult};
use crate::http::json::{Errors, Json, Path, Validate};
use crate::ledger::manual_transactions::{self, ManualEntryContext};
use crate::ledger::model::{Account, AccountType, CategoryKind, NewTransaction, Transaction};
use crate::ledger::prices::{PriceNeeds, PriceRead};
use crate::ledger::{access, accounts, categorize, members, transactions};

/// The external id of a wallet: `picsou:cash:<first day covered>:<activation day>`.
const MARKER: &str = "picsou:cash:";
const WALLET_NAME: &str = "Liquide";
const WALLET_COLOR: &str = "#16a34a";
const UNDETAILED: &str = "Liquide non détaillé";
const IN_POCKET: &str = "Liquide déjà en poche";
/// External ids of the wallet's rows: the credit of a withdrawal, the cash outflow of a Tricount
/// entry, what is left unexplained of a past credit, the cover of a past expense, and the line a
/// count of the pocket wrote.
const CREDIT: &str = "atm:";
const OUTFLOW: &str = "tri:";
const REST: &str = "rest:";
const POCKET: &str = "pocket:";
const COUNT: &str = "count:";
/// Words that make a « retrait » label something else than cash taken out.
const NOT_CASH: &[&str] = &[
    "vir",
    "virement",
    "virements",
    "frais",
    "commission",
    "solde",
];

pub fn is_wallet(account: &Account) -> bool {
    account
        .external_account_id
        .as_deref()
        .is_some_and(|id| id.starts_with(MARKER))
}

/// « RETRAIT DAB 0504 … », « Retrait carte : … », « ATM … »; never a transfer or a fee.
pub(super) fn is_withdrawal(description: &str) -> bool {
    let tokens = anomalies::ascii_tokens(description);
    let has = |w: &str| tokens.iter().any(|t| t == w);
    (has("retrait") || has("dab") || tokens.first().is_some_and(|t| t == "atm"))
        && !NOT_CASH.iter().any(|w| has(w))
}

struct Wallet {
    id: i64,
    /// The first day whose withdrawals the wallet covers.
    since: NaiveDate,
    /// Up to this day included the wallet ends empty: what nothing explains leaves it again.
    activated: NaiveDate,
}

async fn find_wallet(db: impl DbExec<'_>, member_id: i64) -> sqlx::Result<Option<Wallet>> {
    let row: Option<(i64, String)> = db::query_as(
        "SELECT id, external_account_id FROM account WHERE member_id = $1 \
         AND external_account_id LIKE 'picsou:cash:%' AND deleted_at IS NULL ORDER BY id LIMIT 1",
    )
    .bind(member_id)
    .fetch_optional(db)
    .await?;
    Ok(row.and_then(|(id, marker)| {
        let (since, activated) = marker.strip_prefix(MARKER)?.split_once(':')?;
        Some(Wallet {
            id,
            since: since.parse().ok()?,
            activated: activated.parse().ok()?,
        })
    }))
}

/// The wallet of the member and the withdrawals it already took in.
pub(crate) async fn converted(
    conn: &mut crate::db::DbHandle<'_>,
    member_id: i64,
) -> sqlx::Result<(Option<i64>, HashSet<i64>)> {
    let Some(wallet) = find_wallet(&mut *conn, member_id).await? else {
        return Ok((None, HashSet::new()));
    };
    let ids: Vec<String> = db::query_scalar(
        "SELECT external_id FROM \"transaction\" \
         WHERE account_id = $1 AND external_id LIKE 'atm:%'",
    )
    .bind(wallet.id)
    .fetch_all(&mut *conn)
    .await?;
    let ids = ids
        .iter()
        .filter_map(|id| id.strip_prefix(CREDIT)?.parse().ok())
        .collect();
    Ok((Some(wallet.id), ids))
}

#[derive(DbFromRow)]
struct CashEntry {
    id: i64,
    public_key: String,
    external_uuid: String,
    entry_date: NaiveDate,
    entry_type: String,
    description: String,
    total_amount: Decimal,
    currency: String,
    other_share: Decimal,
    match_status: String,
}

impl CashEntry {
    fn key(&self) -> String {
        format!("{OUTFLOW}{}:{}", self.public_key, self.external_uuid)
    }

    fn is_self_paid(&self) -> bool {
        self.match_status == "NEEDS_REVIEW" || self.match_status.starts_with("MATCHED_")
    }
}

async fn entries_of(db: impl DbExec<'_>, member_id: i64) -> sqlx::Result<Vec<CashEntry>> {
    db::query_as(
        "SELECT e.id, c.public_key, e.external_uuid, e.entry_date, e.entry_type, e.description, \
         e.total_amount, e.currency, e.other_share, e.match_status FROM tricount_entry e \
         JOIN tricount_connection c ON c.id = e.connection_id WHERE c.member_id = $1 \
         ORDER BY e.id",
    )
    .bind(member_id)
    .fetch_all(db)
    .await
}

/// A past amount entering or leaving the wallet, in euros.
#[derive(Debug, Clone)]
struct Flow {
    id: i64,
    date: NaiveDate,
    amount: Decimal,
    /// The credits an expense was linked to before the wallet: it draws from them first.
    own: Vec<i64>,
}

/// What stays of each credit, and what each expense found no credit for. An expense draws from
/// its own credits, then from the latest one before it that still has something, then older ones.
fn allocate(lots: &[Flow], demands: &[Flow]) -> (HashMap<i64, Decimal>, HashMap<i64, Decimal>) {
    let mut left: HashMap<i64, Decimal> = lots.iter().map(|l| (l.id, l.amount)).collect();
    let mut lots: Vec<&Flow> = lots.iter().collect();
    lots.sort_by_key(|l| std::cmp::Reverse((l.date, l.id)));
    let mut demands: Vec<&Flow> = demands.iter().collect();
    demands.sort_by_key(|d| (d.date, d.id));
    let mut need: HashMap<i64, Decimal> = demands.iter().map(|d| (d.id, d.amount)).collect();
    let mut take = |demand: i64, lot: i64| {
        if let (Some(need), Some(left)) = (need.get_mut(&demand), left.get_mut(&lot)) {
            let part = (*need).min(*left);
            *need -= part;
            *left -= part;
        }
    };
    for demand in &demands {
        for lot in &demand.own {
            take(demand.id, *lot);
        }
    }
    for demand in &demands {
        for lot in lots.iter().filter(|l| l.date <= demand.date) {
            take(demand.id, lot.id);
        }
    }
    (left, need)
}

/// What a withdrawal had before the wallet took it in, kept in the raw category of its credit:
/// `cash|category|share|share typed`. Whether the category was chosen by hand is not kept: given
/// back, such a flag would keep the withdrawal out of the wallet for good.
#[derive(Debug, Clone, Copy, Default)]
struct Before {
    category: Option<i64>,
    share: Option<Decimal>,
    share_manual: bool,
}

impl Before {
    fn write(self) -> String {
        format!(
            "cash|{}|{}|{}",
            self.category.map(|c| c.to_string()).unwrap_or_default(),
            self.share
                .map(|s| s.normalize().to_string())
                .unwrap_or_default(),
            u8::from(self.share_manual),
        )
    }

    fn read(raw: Option<&str>) -> Self {
        let mut parts = raw.unwrap_or_default().split('|').skip(1);
        let mut next = || parts.next().unwrap_or_default();
        Self {
            category: next().parse().ok(),
            share: next().parse().ok(),
            share_manual: next() == "1",
        }
    }
}

/// An amount in euros. Without a rate it is refused: it must not be booked as euros.
async fn euros(prices: &dyn PriceRead, amount: Decimal, currency: &str) -> AppResult<Decimal> {
    let currency = currency.trim().to_uppercase();
    if currency.is_empty() || currency == "EUR" {
        return Ok(amount);
    }
    match prices.fx_rate_eur(&currency).await {
        Some(rate) if rate > Decimal::ZERO => Ok((amount * rate).round_dp(2)),
        _ => Err(AppError::coded(
            StatusCode::UNPROCESSABLE_ENTITY,
            "CASH_NO_EXCHANGE_RATE",
            format!("No exchange rate for {currency}: try again once it is available"),
        )),
    }
}

/// What these transactions paid, in euros.
async fn paid_by(prices: &dyn PriceRead, legs: &[Leg]) -> AppResult<Decimal> {
    let mut paid = Decimal::ZERO;
    for leg in legs {
        paid += euros(prices, leg.amount, &leg.native_currency).await?;
    }
    Ok(paid.abs())
}

/// Gives the linked transactions of an entry the share that follows from them, typed ones apart.
async fn share_links<'e>(
    tx: &mut DbTx<'e>,
    prices: &dyn PriceRead,
    today: NaiveDate,
    entry: &CashEntry,
    linked: &[i64],
) -> AppResult<()> {
    let legs = load_legs(&mut *tx, linked).await?;
    if legs.is_empty() {
        return Ok(());
    }
    let other_eur = euros(prices, entry.other_share, &entry.currency).await?;
    let share = share_of_legs(prices, today, &legs, other_eur).await;
    for leg in legs.iter().filter(|l| !l.personal_share_manual) {
        set_personal_share(&mut *tx, leg.id, share).await?;
    }
    Ok(())
}

/// The raw category of an outflow: its own withdrawals, then what its amount was computed from.
fn outflow_own(raw: Option<&str>) -> Vec<i64> {
    raw.and_then(|r| r.split('|').nth(1))
        .into_iter()
        .flat_map(|ids| ids.split(','))
        .filter_map(|id| id.parse().ok())
        .collect()
}

fn outflow_source(raw: Option<&str>) -> &str {
    raw.and_then(|r| r.splitn(3, '|').nth(2))
        .unwrap_or_default()
}

fn outflow_meta(own: &[i64], source: &str) -> String {
    let own: Vec<String> = own.iter().map(ToString::to_string).collect();
    format!("cash|{}|{source}", own.join(","))
}

async fn save<'e>(tx: &mut DbTx<'e>, row: &Transaction) -> sqlx::Result<()> {
    transactions::update(&mut *tx, row).await?;
    Ok(())
}

/// A row of the wallet that the reconciliation owns.
fn computed(
    wallet: i64,
    date: NaiveDate,
    label: &str,
    amount: Decimal,
    id: String,
) -> NewTransaction {
    let mut row = NewTransaction::new(wallet, date, label, amount);
    row.external_id = Some(id);
    row.category_manual = true;
    row
}

/// Brings the wallet of the member in line with their bank rows, Tricounts and hand-entered
/// rows. Does nothing without a wallet.
pub async fn reconcile(state: &AppState, member_id: i64) -> AppResult<()> {
    reconcile_from(state, member_id, None).await
}

/// `previous` is the category a transaction had before the member just changed it, so a
/// withdrawal given back to the wallet keeps its origin.
async fn reconcile_from(
    state: &AppState,
    member_id: i64,
    previous: Option<(i64, i64)>,
) -> AppResult<()> {
    if find_wallet(&state.db, member_id).await?.is_none() {
        return Ok(());
    }
    prefetch(state, member_id).await?;
    let mut tx = state.db.begin().await?;
    apply(state, &mut tx, member_id, false, previous).await?;
    tx.commit().await?;
    Ok(())
}

/// The same after an import or an edit that already succeeded: a failure is only logged.
pub async fn reconcile_logged(state: &AppState, member_id: i64) {
    if let Err(e) = reconcile(state, member_id).await {
        tracing::error!("Cash wallet reconciliation failed for member {member_id}: {e}");
    }
}

/// The same after the member changed the category of a transaction.
pub async fn reconcile_recategorized(
    state: &AppState,
    member_id: i64,
    previous: Option<(i64, i64)>,
) {
    if let Err(e) = reconcile_from(state, member_id, previous).await {
        tracing::error!("Cash wallet reconciliation failed for member {member_id}: {e}");
    }
}

/// The exchange rates, read before the write transaction.
pub(super) async fn prefetch(state: &AppState, member_id: i64) -> AppResult<()> {
    let currencies: Vec<String> = db::query_scalar(
        "SELECT DISTINCT e.currency FROM tricount_entry e \
         JOIN tricount_connection c ON c.id = e.connection_id WHERE c.member_id = $1",
    )
    .bind(member_id)
    .fetch_all(&state.db)
    .await?;
    let booked: Vec<String> = db::query_scalar(
        "SELECT DISTINCT t.native_currency FROM \"transaction\" t \
         JOIN account a ON a.id = t.account_id WHERE a.member_id = $1",
    )
    .bind(member_id)
    .fetch_all(&state.db)
    .await?;
    let mut needs = PriceNeeds::default();
    for currency in currencies
        .iter()
        .chain(&booked)
        .filter(|c| !c.eq_ignore_ascii_case("EUR"))
    {
        needs.currency(currency);
    }
    state
        .ledger
        .prices
        .prefetch(&needs, state.clock.today())
        .await;
    Ok(())
}

/// The whole reconciliation, in one transaction. `activating` also takes in the withdrawals the
/// member had categorised by hand: later on such a category keeps a withdrawal out.
async fn apply<'e>(
    state: &AppState,
    tx: &mut DbTx<'e>,
    member_id: i64,
    activating: bool,
    previous: Option<(i64, i64)>,
) -> AppResult<()> {
    let Some(wallet) = find_wallet(&mut *tx, member_id).await? else {
        return Ok(());
    };
    // Two reconciliations of one member take turns.
    members::lock(&mut *tx, member_id).await?;
    let today = state.clock.today();
    let now = state.clock.now();
    let prices = &*state.ledger.prices;

    let categorization = {
        let mut handle = tx.as_handle();
        let knowledge_base = state.ledger.knowledge_base_on(&mut handle).await?;
        categorize::load_context_on(&mut handle, knowledge_base, member_id, now).await?
    };
    let transfer = categorize::categories_by_slug_on(&mut tx.as_handle(), member_id, now)
        .await?
        .remove(categorize::TRANSFER_SLUG)
        .filter(|c| c.kind == CategoryKind::Transfer)
        .ok_or_else(|| AppError::BadRequest("No internal transfer category".to_owned()))?
        .id;
    let categories = categorize::categories_of_member(&mut *tx, member_id, true).await?;
    let of_kind = |kind| -> HashSet<i64> {
        categories
            .iter()
            .filter(|c| c.kind == kind)
            .map(|c| c.id)
            .collect()
    };
    let transfer_ids = of_kind(CategoryKind::Transfer);
    let expense_ids = of_kind(CategoryKind::Expense);
    let is_transfer = |id: Option<i64>| id.is_some_and(|id| transfer_ids.contains(&id));

    let owned: Vec<Account> = access::readable_accounts(&mut tx.as_handle(), member_id)
        .await?
        .into_iter()
        .filter(|a| a.member_id == member_id)
        .collect();
    let shares = access::shares_for(&mut tx.as_handle(), &owned, member_id).await?;
    // Own, whole, everyday accounts: a shared one holds shared spending.
    let eligible: HashSet<i64> = owned
        .iter()
        .filter(|a| {
            a.is_displayed()
                && matches!(
                    a.account_type,
                    AccountType::Checking | AccountType::CreditCard
                )
                && !a.exclude_from_net_worth
                && shares.get(&a.id).is_none_or(|s| *s >= Decimal::ONE_HUNDRED)
        })
        .map(|a| a.id)
        .collect();

    let mut entries = entries_of(&mut *tx, member_id).await?;
    let mut links: HashMap<i64, Vec<i64>> = HashMap::new();
    for row in link_rows(&mut *tx, member_id).await? {
        links
            .entry(row.entry_id)
            .or_default()
            .push(row.transaction_id);
    }
    let paid_linked: HashSet<i64> = entries
        .iter()
        .filter(|e| e.is_self_paid())
        .filter_map(|e| links.get(&e.id))
        .flatten()
        .copied()
        .collect();

    // A share typed on a linked withdrawal, told apart from the one a link by hand computed.
    let mut typed_linked: HashSet<i64> = HashSet::new();
    for entry in entries.iter().filter(|e| e.is_self_paid()) {
        let Some(linked) = links.get(&entry.id) else {
            continue;
        };
        let legs = load_legs(&mut *tx, linked).await?;
        if !legs.iter().any(|l| l.personal_share_manual) {
            continue;
        }
        let link_share = if entry.match_status == "MATCHED_MANUAL" {
            let other_eur = euros(prices, entry.other_share, &entry.currency).await?;
            Some(share_of_legs(prices, today, &legs, other_eur).await)
        } else {
            None
        };
        typed_linked.extend(legs.iter().filter(|l| l.is_typed(link_share)).map(|l| l.id));
    }
    // What gets in, and stays in: cash taken out of an account the budget shows.
    let enters = |source: &Transaction| {
        // shortcut: euro accounts only; convert at the booked rate if a wallet ever needs others.
        eligible.contains(&source.account_id)
            && source.amount < Decimal::ZERO
            && !source.budget_neutral
            && source.native_currency.eq_ignore_ascii_case("EUR")
            && is_withdrawal(&source.description)
    };
    let expense_by_hand = |source: &Transaction| {
        source.category_manual && source.category_id.is_some() && !is_transfer(source.category_id)
    };

    // 1. The credits follow their withdrawals.
    let rows = wallet_rows(tx, wallet.id).await?;
    let mut credited: HashMap<i64, Transaction> = HashMap::new();
    for row in &rows {
        if let Some(id) = external_number(row, CREDIT) {
            credited.insert(id, row.clone());
        }
    }
    let ids: Vec<i64> = credited.keys().copied().collect();
    let sources: HashMap<i64, Transaction> =
        transactions::find_by_ids_and_member(&mut *tx, &ids, member_id)
            .await?
            .into_iter()
            .map(|t| (t.id, t))
            .collect();
    let mut rejected = HashSet::new();
    // Rows still there that left the wallet: their links come back to them.
    let mut released = HashSet::new();
    for (source_id, mut credit) in credited.clone() {
        let source = sources.get(&source_id);
        let before = Before::read(credit.category.as_deref());
        let keep = source.filter(|s| enters(s) && !expense_by_hand(s));
        let Some(source) = keep else {
            match source {
                // Given an expense category by hand: it keeps that one, and gets its share back.
                Some(s) if expense_by_hand(s) => restore_share(tx, source_id, before).await?,
                // No longer eligible, or its account deleted (a restore brings the row back).
                _ => release(tx, source_id, before, transfer).await?,
            }
            if source.is_some() {
                released.insert(source_id);
            }
            transactions::delete(&mut *tx, credit.id).await?;
            credited.remove(&source_id);
            rejected.insert(source_id);
            continue;
        };
        if !is_transfer(source.category_id) || source.personal_share_percent.is_some() {
            neutralize(tx, source.id, transfer).await?;
        }
        if credit.date != source.date || credit.amount != -source.amount {
            credit.date = source.date;
            credit.amount = -source.amount;
            save(tx, &credit).await?;
        }
    }

    // 2. New withdrawals come in, an internal transfer included: it is where they belong.
    let account_ids: Vec<i64> = eligible.iter().copied().collect();
    let until = today.checked_add_days(Days::new(31)).unwrap_or(today);
    let found =
        transactions::find_by_accounts_between(&mut *tx, &account_ids, wallet.since, until).await?;
    for source in found {
        if !enters(&source)
            || credited.contains_key(&source.id)
            || rejected.contains(&source.id)
            || (expense_by_hand(&source) && !activating)
        {
            continue;
        }
        let linked = paid_linked.contains(&source.id);
        let share_manual = if linked {
            typed_linked.contains(&source.id)
        } else {
            source.personal_share_manual
        };
        let previous_category = previous
            .filter(|&(id, category)| id == source.id && !transfer_ids.contains(&category))
            .filter(|_| is_transfer(source.category_id))
            .map(|(_, category)| category);
        let before = Before {
            category: previous_category.or(source.category_id),
            // The share a link computed is the link's: it goes with the outflow.
            share: source
                .personal_share_percent
                .filter(|_| !linked || share_manual),
            share_manual,
        };
        let mut credit = computed(
            wallet.id,
            source.date,
            &source.description,
            -source.amount,
            format!("{CREDIT}{}", source.id),
        );
        credit.category_id = Some(transfer);
        credit.category = Some(before.write());
        let credit = transactions::insert(&mut *tx, &credit, now).await?;
        neutralize(tx, source.id, transfer).await?;
        credited.insert(source.id, credit);
    }

    // 3. An expense linked to a withdrawal is linked to a cash outflow instead.
    let mut outflows: HashMap<String, Transaction> = wallet_rows(tx, wallet.id)
        .await?
        .into_iter()
        .filter_map(|t| {
            Some((
                t.external_id.clone().filter(|id| id.starts_with(OUTFLOW))?,
                t,
            ))
        })
        .collect();
    for entry in entries.iter_mut().filter(|e| e.is_self_paid()) {
        let mut linked = links.get(&entry.id).cloned().unwrap_or_default();
        let key = entry.key();
        // A withdrawal that left the wallet is linked to its expense again.
        if let Some(outflow) = outflows.get_mut(&key) {
            let mut own = outflow_own(outflow.category.as_deref());
            let back: Vec<i64> = own
                .iter()
                .copied()
                .filter(|id| released.contains(id))
                .collect();
            if !back.is_empty() && linked.contains(&outflow.id) {
                own.retain(|id| !back.contains(id));
                outflow.category = Some(outflow_meta(
                    &own,
                    outflow_source(outflow.category.as_deref()),
                ));
                save(tx, outflow).await?;
                linked.extend(back);
                set_links(tx, entry.id, &linked, now).await?;
                links.insert(entry.id, linked.clone());
            }
        }
        let withdrawals: Vec<i64> = linked
            .iter()
            .copied()
            .filter(|id| credited.contains_key(id))
            .collect();
        if withdrawals.is_empty() {
            continue;
        }
        let befores: Vec<Before> = withdrawals
            .iter()
            .filter_map(|id| credited.get(id))
            .map(|c| Before::read(c.category.as_deref()))
            .collect();
        let mut outflow = match outflows.get(&key) {
            Some(row) => row.clone(),
            None => {
                // An expense category if any of them had one; only transfers keep it one.
                let category = befores
                    .iter()
                    .filter_map(|b| b.category)
                    .find(|c| !transfer_ids.contains(c))
                    .or_else(|| befores.iter().find_map(|b| b.category));
                let row = stub_outflow(tx, &wallet, entry, category, &categorization, now).await?;
                if let Some(typed) = befores.iter().find(|b| b.share_manual) {
                    restore_share(tx, row.id, *typed).await?;
                }
                row
            }
        };
        let mut own = outflow_own(outflow.category.as_deref());
        let added: Vec<i64> = withdrawals
            .iter()
            .copied()
            .filter(|id| !own.contains(id))
            .collect();
        own.extend(added);
        outflow.category = Some(outflow_meta(
            &own,
            outflow_source(outflow.category.as_deref()),
        ));
        save(tx, &outflow).await?;
        let mut wanted: Vec<i64> = linked
            .into_iter()
            .filter(|id| !withdrawals.contains(id) && *id != outflow.id)
            .collect();
        wanted.push(outflow.id);
        set_links(tx, entry.id, &wanted, now).await?;
        db::query("UPDATE tricount_entry SET match_status = 'MATCHED_MANUAL', match_score = 100 WHERE id = $1")
            .bind(entry.id)
            .execute(&mut *tx)
            .await?;
        entry.match_status = "MATCHED_MANUAL".to_owned();
        links.insert(entry.id, wanted);
        outflows.insert(key, outflow);
    }

    // 4. The outflow belongs to its entry: it takes what the other links did not pay.
    let mut attached = HashSet::new();
    for entry in &entries {
        let key = entry.key();
        let Some(mut outflow) = outflows.get(&key).cloned() else {
            continue;
        };
        let Some(linked) = links.get(&entry.id).filter(|l| l.contains(&outflow.id)) else {
            continue;
        };
        attached.insert(outflow.id);
        let others: Vec<i64> = linked
            .iter()
            .copied()
            .filter(|id| *id != outflow.id)
            .collect();
        let paid = paid_by(prices, &load_legs(&mut *tx, &others).await?).await?;
        let source = format!(
            "{}|{}|{}",
            entry.total_amount.normalize(),
            entry.currency,
            paid.normalize()
        );
        let mut amount = outflow.amount.abs();
        if outflow_source(outflow.category.as_deref()) != source {
            let total = euros(prices, entry.total_amount, &entry.currency).await?;
            amount = (total - paid).round_dp(2);
        }
        if amount <= Decimal::ZERO {
            set_links(tx, entry.id, &others, now).await?;
            share_links(tx, prices, today, entry, &others).await?;
            attached.remove(&outflow.id);
            continue;
        }
        if !entry.entry_type.eq_ignore_ascii_case("INCOME") {
            amount = -amount;
        }
        let meta = outflow_meta(&outflow_own(outflow.category.as_deref()), &source);
        outflow.date = entry.entry_date;
        outflow.description.clone_from(&entry.description);
        outflow.amount = amount;
        outflow.category = Some(meta);
        save(tx, &outflow).await?;

        share_links(tx, prices, today, entry, linked).await?;
    }
    // Unlinked, ignored or removed: the outflow goes. Without its Tricount connection it stays,
    // the money was spent all the same.
    let connected: Vec<String> = db::query_scalar(
        "SELECT public_key FROM tricount_connection \
         WHERE member_id = $1 AND last_synced_at IS NOT NULL",
    )
    .bind(member_id)
    .fetch_all(&mut *tx)
    .await?;
    for (key, outflow) in &outflows {
        if !attached.contains(&outflow.id)
            && connected
                .iter()
                .any(|public| key.starts_with(&format!("{OUTFLOW}{public}:")))
        {
            transactions::delete(&mut *tx, outflow.id).await?;
        }
    }

    // 5. The past ends at zero.
    let rows = wallet_rows(tx, wallet.id).await?;
    let mut lots = Vec::new();
    let mut demands = Vec::new();
    let mut meta_of_lot = HashMap::new();
    let mut existing: HashMap<String, Transaction> = HashMap::new();
    for row in rows {
        let id = row.external_id.clone().unwrap_or_default();
        if id.starts_with(REST) || id.starts_with(POCKET) {
            existing.insert(id, row);
            continue;
        }
        if row.date > wallet.activated || id.starts_with(COUNT) {
            continue;
        }
        let eur = euros(prices, row.amount.abs(), &row.native_currency).await?;
        let mut flow = Flow {
            id: row.id,
            date: row.date,
            amount: eur,
            own: Vec::new(),
        };
        if row.amount > Decimal::ZERO {
            if id.starts_with(CREDIT) {
                meta_of_lot.insert(row.id, Before::read(row.category.as_deref()));
            }
            lots.push(flow);
        } else {
            if id.starts_with(OUTFLOW) {
                flow.own = outflow_own(row.category.as_deref())
                    .iter()
                    .filter_map(|source| credited.get(source))
                    .map(|credit| credit.id)
                    .collect();
            }
            demands.push(flow);
        }
    }
    let (left, short) = allocate(&lots, &demands);
    // Money received in cash has no category of its own: what nothing explains of it is spent
    // like the withdrawals most often are.
    let mut counts: BTreeMap<i64, usize> = BTreeMap::new();
    for credit in credited.values() {
        if let Some(category) = Before::read(credit.category.as_deref())
            .category
            .filter(|c| expense_ids.contains(c))
        {
            *counts.entry(category).or_default() += 1;
        }
    }
    let usual = counts
        .iter()
        .max_by_key(|&(&id, &n)| (n, std::cmp::Reverse(id)))
        .map(|(&id, _)| id);

    let mut wanted = Vec::new();
    for lot in &lots {
        let amount = left.get(&lot.id).copied().unwrap_or_default();
        if amount > Decimal::ZERO {
            let (category, share) = meta_of_lot
                .get(&lot.id)
                .map_or((usual, None), |b| (b.category, b.share));
            let row = computed(
                wallet.id,
                lot.date,
                UNDETAILED,
                -amount,
                format!("{REST}{}", lot.id),
            );
            wanted.push((row, category, share));
        }
    }
    for demand in &demands {
        let amount = short.get(&demand.id).copied().unwrap_or_default();
        if amount > Decimal::ZERO {
            let row = computed(
                wallet.id,
                demand.date,
                IN_POCKET,
                amount,
                format!("{POCKET}{}", demand.id),
            );
            wanted.push((row, Some(transfer), None));
        }
    }
    for (mut row, category, share) in wanted {
        match existing.remove(row.external_id.as_deref().unwrap_or_default()) {
            // The category and share of a line already there may be the member's.
            Some(mut old) => {
                // Only a sale's line starts without a category the member could have chosen.
                let uncategorized = old.category_id.is_none()
                    && category.is_some()
                    && external_number(&old, REST)
                        .is_some_and(|lot| !meta_of_lot.contains_key(&lot));
                if uncategorized {
                    old.category_id = category;
                }
                if uncategorized || old.date != row.date || old.amount != row.amount {
                    old.date = row.date;
                    old.amount = row.amount;
                    save(tx, &old).await?;
                }
            }
            None => {
                row.category_id = category;
                let inserted = transactions::insert(&mut *tx, &row, now).await?;
                if let Some(share) = share {
                    set_personal_share(&mut *tx, inserted.id, share).await?;
                }
            }
        }
    }
    for old in existing.into_values() {
        transactions::delete(&mut *tx, old.id).await?;
    }

    rebalance(state, tx, member_id, wallet.id).await
}

fn external_number(row: &Transaction, prefix: &str) -> Option<i64> {
    row.external_id
        .as_deref()?
        .strip_prefix(prefix)?
        .parse()
        .ok()
}

async fn wallet_rows<'e>(tx: &mut DbTx<'e>, wallet: i64) -> sqlx::Result<Vec<Transaction>> {
    transactions::find_by_account_newest_first(&mut *tx, wallet).await
}

/// A withdrawal is money moved to the pocket: a transfer, counted for the whole of it.
async fn neutralize<'e>(tx: &mut DbTx<'e>, id: i64, transfer: i64) -> sqlx::Result<()> {
    db::query(
        "UPDATE \"transaction\" SET category_id = $2, category_manual = true, \
         personal_share_percent = NULL, personal_share_manual = false, \
         ai_suggested_category_id = NULL, ai_confidence = NULL WHERE id = $1",
    )
    .bind(id)
    .bind(transfer)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Undoes [neutralize] from what the credit kept, unless the member changed the category since.
/// A row that is gone for good changes nothing.
async fn release<'e>(
    tx: &mut DbTx<'e>,
    id: i64,
    before: Before,
    transfer: i64,
) -> sqlx::Result<()> {
    db::query(
        "UPDATE \"transaction\" SET category_id = $2, category_manual = false, \
         personal_share_percent = $3, personal_share_manual = $4 \
         WHERE id = $1 AND category_id = $5",
    )
    .bind(id)
    .bind(before.category)
    .bind(before.share)
    .bind(before.share_manual)
    .bind(transfer)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

async fn restore_share<'e>(tx: &mut DbTx<'e>, id: i64, before: Before) -> sqlx::Result<()> {
    db::query(
        "UPDATE \"transaction\" SET personal_share_percent = $2, personal_share_manual = $3 \
         WHERE id = $1",
    )
    .bind(id)
    .bind(before.share)
    .bind(before.share_manual)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// An empty outflow for an entry: the reconciliation gives it its amount and share.
async fn stub_outflow<'e>(
    tx: &mut DbTx<'e>,
    wallet: &Wallet,
    entry: &CashEntry,
    category: Option<i64>,
    categorization: &categorize::CategorizationContext,
    now: chrono::DateTime<chrono::Utc>,
) -> sqlx::Result<Transaction> {
    let mut row = NewTransaction::new(
        wallet.id,
        entry.entry_date,
        &entry.description,
        Decimal::ZERO,
    );
    row.external_id = Some(entry.key());
    match category {
        Some(category) => row.category_id = Some(category),
        None => {
            categorize::auto_categorize(&mut row, categorization);
        }
    }
    transactions::insert(&mut *tx, &row, now).await
}

async fn rebalance<'e>(
    state: &AppState,
    tx: &mut DbTx<'e>,
    member_id: i64,
    wallet: i64,
) -> AppResult<()> {
    let account = access::require_owner(&mut tx.as_handle(), wallet, member_id).await?;
    let ctx = ManualEntryContext {
        prices: &*state.ledger.prices,
        today: state.clock.today(),
        now: state.clock.now(),
    };
    manual_transactions::recompute_derived_state(&mut tx.as_handle(), ctx, &account).await
}

/// `POST /api/cash-wallet`: opens the member's wallet and takes their past withdrawals in.
pub(super) async fn activate(State(state): State<AppState>, auth: Auth) -> AppResult<StatusCode> {
    let member_id = auth.member_id;
    let today = state.clock.today();
    prefetch(&state, member_id).await?;
    let mut tx = state.db.begin().await?;
    // Two activations take turns: the second one finds the wallet.
    members::lock(&mut tx, member_id).await?;
    if find_wallet(&mut tx, member_id).await?.is_some() {
        return Err(AppError::coded(
            StatusCode::CONFLICT,
            "CASH_WALLET_OPEN",
            "The cash wallet is already open",
        ));
    }
    // It covers everything since the member's first Tricount expense.
    let first: Option<NaiveDate> = db::query_scalar(
        "SELECT MIN(e.entry_date) FROM tricount_entry e \
         JOIN tricount_connection c ON c.id = e.connection_id \
         WHERE c.member_id = $1 AND e.entry_type = 'NORMAL' AND e.match_status <> 'IGNORED'",
    )
    .bind(member_id)
    .fetch_one(&mut tx)
    .await?;
    let linked: Vec<(NaiveDate, String)> = db::query_as(
        "SELECT t.date, t.description FROM tricount_entry_transaction l \
         JOIN tricount_entry e ON e.id = l.entry_id \
         JOIN tricount_connection c ON c.id = e.connection_id \
         JOIN \"transaction\" t ON t.id = l.transaction_id WHERE c.member_id = $1",
    )
    .bind(member_id)
    .fetch_all(&mut tx)
    .await?;
    // A withdrawal made before the first expense it paid is covered too.
    let since = linked
        .into_iter()
        .filter(|(_, label)| is_withdrawal(label))
        .map(|(date, _)| date)
        .chain(first)
        .min()
        .map_or(today, |date| date.min(today));

    let mut account = accounts::NewAccount::new(member_id, WALLET_NAME, AccountType::Checking);
    account.is_manual = true;
    account.exclude_from_net_worth = true;
    account.color = WALLET_COLOR.to_owned();
    account.external_account_id = Some(format!("{MARKER}{since}:{today}"));
    account.opened_at = Some(since);
    accounts::insert(&mut tx, &account, state.clock.now()).await?;
    apply(&state, &mut tx, member_id, true, None).await?;
    tx.commit().await?;
    Ok(StatusCode::CREATED)
}

#[derive(Debug, Deserialize)]
pub(super) struct CountRequest {
    #[serde(default, with = "rust_decimal::serde::arbitrary_precision_option")]
    amount: Option<Decimal>,
}

impl Validate for CountRequest {
    fn validate(&self, errors: &mut Errors) {
        errors.not_null("amount", self.amount.as_ref());
        if self
            .amount
            .is_some_and(|a| a.is_sign_negative() && !a.is_zero())
        {
            errors.add("amount", "must be greater than or equal to 0");
        }
    }
}

/// `POST /api/cash-wallet/count`: « Il me reste X », one line for the difference.
pub(super) async fn count(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<CountRequest>,
) -> AppResult<StatusCode> {
    let member_id = auth.member_id;
    let now = state.clock.now();
    reconcile(&state, member_id).await?;
    let mut tx = state.db.begin().await?;
    // Read and written under the lock: the same count sent twice writes one line.
    members::lock(&mut tx, member_id).await?;
    let wallet = find_wallet(&mut tx, member_id)
        .await?
        .ok_or_else(no_wallet)?;
    // A second count the same day replaces the first: no line undoes another.
    db::query(
        "DELETE FROM \"transaction\" WHERE account_id = $1 AND date = $2 \
         AND external_id LIKE 'count:%'",
    )
    .bind(wallet.id)
    .bind(state.clock.today())
    .execute(&mut tx)
    .await?;
    rebalance(&state, &mut tx, member_id, wallet.id).await?;
    let balance = access::require_owner(&mut tx.as_handle(), wallet.id, member_id)
        .await?
        .current_balance;
    let diff = (req.amount.unwrap_or_default() - balance).round_dp(2);
    if !diff.is_zero() {
        let found = diff > Decimal::ZERO;
        let label = if found { IN_POCKET } else { UNDETAILED };
        let mut row = NewTransaction::new(wallet.id, state.clock.today(), label, diff);
        row.is_manual = true;
        row.external_id = Some(format!("{COUNT}{}", uuid::Uuid::new_v4()));
        if found {
            row.category_id =
                categorize::categories_by_slug_on(&mut tx.as_handle(), member_id, now)
                    .await?
                    .remove(categorize::TRANSFER_SLUG)
                    .map(|c| c.id);
            row.category_manual = true;
        }
        transactions::insert(&mut tx, &row, now).await?;
        rebalance(&state, &mut tx, member_id, wallet.id).await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

fn no_wallet() -> AppError {
    AppError::coded(
        StatusCode::CONFLICT,
        "CASH_WALLET_CLOSED",
        "The cash wallet is not open",
    )
}

/// `POST /api/tricount/entries/{entryId}/cash`: « Payé en liquide » and « Reçu en liquide ».
/// What the other links did not pay leaves, or enters, the wallet. Twice is once.
pub(super) async fn pay_in_cash(
    State(state): State<AppState>,
    auth: Auth,
    Path(entry_id): Path<i64>,
) -> AppResult<StatusCode> {
    let member_id = auth.member_id;
    let now = state.clock.now();
    let entry = load_member_entry(&mut state.db.pool_handle(), entry_id, member_id).await?;
    require_self_paid(&entry.match_status)?;
    // Withdrawals linked so far join the wallet first.
    reconcile(&state, member_id).await?;
    prefetch(&state, member_id).await?;

    let mut tx = state.db.begin().await?;
    // Read under the lock: a second click finds the outflow of the first.
    members::lock(&mut tx, member_id).await?;
    let wallet = find_wallet(&mut tx, member_id)
        .await?
        .ok_or_else(no_wallet)?;
    let entry = entries_of(&mut tx, member_id)
        .await?
        .into_iter()
        .find(|e| e.id == entry_id)
        .ok_or_else(|| AppError::NotFound("Tricount entry not found".to_owned()))?;
    let linked: Vec<i64> = link_rows(&mut tx, member_id)
        .await?
        .into_iter()
        .filter(|row| row.entry_id == entry_id)
        .map(|row| row.transaction_id)
        .collect();
    let key = entry.key();
    let outflow = transactions::find_by_account_and_external_id(&mut tx, wallet.id, &key).await?;
    if outflow.as_ref().is_some_and(|o| linked.contains(&o.id)) {
        return Ok(StatusCode::NO_CONTENT);
    }
    if link_rows(&mut tx, member_id)
        .await?
        .iter()
        .any(|row| row.entry_id != entry_id && linked.contains(&row.transaction_id))
    {
        return Err(super::shared_payment(
            "This payment is shared between several expenses: cash cannot complete it",
        ));
    }
    let prices = &*state.ledger.prices;
    let paid = paid_by(prices, &load_legs(&mut tx, &linked).await?).await?;
    if euros(prices, entry.total_amount, &entry.currency).await? <= paid {
        return Err(AppError::coded(
            StatusCode::BAD_REQUEST,
            "CASH_ALREADY_PAID",
            "The linked transactions already paid this entry",
        ));
    }
    let outflow = match outflow {
        Some(row) => row,
        None => {
            let categorization = {
                let mut handle = tx.as_handle();
                let knowledge_base = state.ledger.knowledge_base_on(&mut handle).await?;
                categorize::load_context_on(&mut handle, knowledge_base, member_id, now).await?
            };
            stub_outflow(&mut tx, &wallet, &entry, None, &categorization, now).await?
        }
    };
    let mut wanted = linked;
    wanted.push(outflow.id);
    set_links(&mut tx, entry_id, &wanted, now).await?;
    db::query(
        "UPDATE tricount_entry SET match_status = 'MATCHED_MANUAL', match_score = 100, \
         updated_at = $2 WHERE id = $1",
    )
    .bind(entry_id)
    .bind(now)
    .execute(&mut tx)
    .await?;
    apply(&state, &mut tx, member_id, false, None).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flow(id: i64, day: u32, amount: i64, own: &[i64]) -> Flow {
        Flow {
            id,
            date: NaiveDate::from_ymd_opt(2026, 1, day).unwrap_or_default(),
            amount: Decimal::from(amount),
            own: own.to_vec(),
        }
    }

    #[test]
    fn withdrawals_are_recognised_and_transfers_and_fees_are_not() {
        for label in [
            "RETRAIT DAB 0504 VILLE BANQUE CARTE 0112",
            "Retrait carte : NOM",
            "ATM 1234 LISBOA",
        ] {
            assert!(is_withdrawal(label), "{label}");
        }
        for label in [
            "PayPal — Retrait solde (NOM)",
            "VIR RETRAIT LIVRET",
            "FRAIS RETRAIT DAB",
            "COMMISSION RETRAIT",
            "CB BOULANGERIE",
        ] {
            assert!(!is_withdrawal(label), "{label}");
        }
    }

    #[test]
    fn an_expense_draws_from_its_own_credit_then_from_the_latest_before_it() {
        let lots = [
            flow(1, 2, 100, &[]),
            flow(2, 5, 50, &[]),
            flow(3, 9, 40, &[]),
        ];
        let demands = [
            flow(7, 6, 70, &[]),
            flow(8, 1, 40, &[3]),
            flow(9, 7, 90, &[]),
        ];
        let (left, short) = allocate(&lots, &demands);
        assert_eq!(left[&3], Decimal::ZERO, "drawn by the expense linked to it");
        assert_eq!(left[&2], Decimal::ZERO);
        assert_eq!(left[&1], Decimal::ZERO);
        assert_eq!(short[&7], Decimal::ZERO);
        assert_eq!(short[&8], Decimal::ZERO);
        assert_eq!(short[&9], Decimal::from(10));
    }
}
