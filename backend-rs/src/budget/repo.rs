//! The budget and cashflow queries of TransactionRepository and CategoryRepository.
//!
//! Hidden accounts are left out of the aggregates, as the dashboard does (a second connector
//! often syncs the same bank account), and budget-neutral rows (money moving inside an
//! investment wrapper) out of everything here. Soft-deleted accounts are never joined.

use std::collections::HashMap;

use crate::AppState;
use crate::db::{Db, DbFromRow};
use chrono::NaiveDate;
use rust_decimal::Decimal;

use crate::db::DbExec;
use crate::ledger::access;
use crate::ledger::accounts;
use crate::ledger::categorize;
use crate::ledger::decimal::{HALF_UP, set_scale};
use crate::ledger::manual_transactions::TransactionResponse;
use crate::ledger::model::{
    Account, CATEGORY_COLUMNS, Category, CategoryKind, TRANSACTION_COLUMNS, Transaction,
};
use crate::ledger::prices::PriceRead;

const TX: &str = TRANSACTION_COLUMNS;
const CATEGORY: &str = CATEGORY_COLUMNS;

/// The budget is in euros. A row in another currency (SimpleFIN, a manual or imported
/// transaction) is converted with the current EUR rate, as account balances are; without a rate
/// `PriceRead::to_eur` leaves it unconverted and logs it, like every other ledger total.
fn is_eur(currency: &str) -> bool {
    let currency = currency.trim();
    currency.is_empty() || currency.eq_ignore_ascii_case("EUR")
}

async fn amount_in_eur(
    prices: &dyn PriceRead,
    today: NaiveDate,
    amount: Decimal,
    currency: &str,
) -> Decimal {
    if is_eur(currency) {
        amount
    } else {
        prices
            .to_eur(Some(amount), currency.trim(), None, today)
            .await
            .round_dp(2)
    }
}

/// Converts the amount of every non-EUR row to euros in place.
pub async fn amounts_in_eur(prices: &dyn PriceRead, today: NaiveDate, rows: &mut [Transaction]) {
    for row in rows {
        row.amount = amount_in_eur(prices, today, row.amount, &row.native_currency).await;
    }
}

fn member_join() -> &'static str {
    "FROM \"transaction\" t JOIN account a ON a.id = t.account_id AND a.deleted_at IS NULL"
}

/// Both recurring detection and budget summaries use the same visibility and ordering rules.
fn member_range(columns: &str) -> String {
    format!(
        "SELECT {columns} {} WHERE a.member_id = $1 AND a.hidden = false AND t.budget_neutral = false \
         AND t.date BETWEEN $2 AND $3 ORDER BY t.date, t.id",
        member_join()
    )
}

/// Applies an account's ownership share (or per-transaction personal share override) to a EUR
/// budget amount, rounding split amounts to cents. At 100% the value passes through untouched so
/// existing scales never shift.
pub(super) fn weigh_eur(amount: Decimal, share_percent: Decimal) -> Decimal {
    if share_percent == Decimal::ONE_HUNDRED {
        return amount;
    }
    if amount.is_zero() || share_percent.is_zero() {
        return Decimal::ZERO;
    }
    set_scale(access::weigh(amount, share_percent), 2, HALF_UP)
}

/// Resolves the effective personal share of a transaction: per-transaction override when set,
/// otherwise the account's ownership share.
pub(super) fn effective_share(tx_share: Option<Decimal>, account_share: Decimal) -> Decimal {
    tx_share.unwrap_or(account_share)
}

/// Visible (non-hidden, non-deleted) readable accounts for `member_id` with a positive ownership
/// share, returning their ids and share percentages keyed by account id.
pub(super) async fn visible_account_shares(
    db: &Db,
    member_id: i64,
) -> sqlx::Result<(Vec<i64>, HashMap<i64, Decimal>)> {
    let mut conn = db.pool_handle();
    let mut visible = access::readable_accounts(&mut conn, member_id).await?;
    visible.retain(|a| !a.hidden);
    let mut shares = access::shares_for(&mut conn, &visible, member_id).await?;
    shares.retain(|_, share| *share > Decimal::ZERO);
    let ids: Vec<i64> = visible
        .into_iter()
        .filter(|a| shares.contains_key(&a.id))
        .map(|a| a.id)
        .collect();
    Ok((ids, shares))
}

/// Earliest non-budget-neutral transaction date across the member's visible readable accounts.
pub(super) async fn earliest_transaction_date(
    db: &Db,
    member_id: i64,
) -> sqlx::Result<Option<NaiveDate>> {
    let (account_ids, _) = visible_account_shares(db, member_id).await?;
    if account_ids.is_empty() {
        return Ok(None);
    }
    crate::db::query_scalar(
        "SELECT MIN(t.date) FROM \"transaction\" t \
         WHERE t.account_id = ANY($1) AND t.budget_neutral = false",
    )
    .bind(&account_ids)
    .fetch_one(db)
    .await
}

/// Resolves a [`super::params::PeriodRequest`] into `(period, from, to)`.
pub(super) async fn resolve_period(
    db: &Db,
    member_id: i64,
    req: super::params::PeriodRequest,
    cycle_start_day: u32,
) -> sqlx::Result<(super::cycle::CashflowPeriod, NaiveDate, NaiveDate)> {
    match req.period {
        super::cycle::CashflowPeriod::Custom => Ok((
            super::cycle::CashflowPeriod::Custom,
            req.from.unwrap_or(req.anchor),
            req.to.unwrap_or(req.anchor),
        )),
        super::cycle::CashflowPeriod::All => {
            let earliest = earliest_transaction_date(db, member_id).await?;
            let (from, to) = super::cycle::all_time_range(earliest, req.anchor);
            Ok((super::cycle::CashflowPeriod::All, from, to))
        }
        other => {
            let (from, to) = super::cycle::range(other, req.anchor, cycle_start_day);
            Ok((other, from, to))
        }
    }
}

/// The member's own visible non-hidden transactions eligible for recurring detection:
/// budget-neutral rows and TRANSFER-categorized rows are excluded, as are accounts where the
/// member's explicit ownership share is zero.
pub(super) async fn detectable_between(
    db: &Db,
    member_id: i64,
    from: NaiveDate,
    to: NaiveDate,
) -> sqlx::Result<Vec<Transaction>> {
    let owned = accounts::find_visible_by_member(db, member_id).await?;
    let shares = access::shares_for(db, &owned, member_id).await?;
    let account_ids: Vec<i64> = owned
        .into_iter()
        .filter(|a| shares.get(&a.id).copied().unwrap_or_default() > Decimal::ZERO)
        .map(|a| a.id)
        .collect();
    if account_ids.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT {TX} {} LEFT JOIN category c ON c.id = t.category_id \
         WHERE t.account_id = ANY($1) AND a.hidden = false AND t.budget_neutral = false \
         AND (c.id IS NULL OR c.kind <> 'TRANSFER'::category_kind) \
         AND t.date BETWEEN $2 AND $3 ORDER BY t.date, t.id",
        member_join()
    );
    crate::db::query_as(&sql)
        .bind(&account_ids)
        .bind(from)
        .bind(to)
        .fetch_all(db)
        .await
}

pub async fn member_between<'e>(
    db: impl DbExec<'e>,
    member_id: i64,
    from: NaiveDate,
    to: NaiveDate,
) -> sqlx::Result<Vec<Transaction>> {
    crate::db::query_as(&member_range(TX))
        .bind(member_id)
        .bind(from)
        .bind(to)
        .fetch_all(db)
        .await
}

/// Summaries only need seven fields. The external id pairs a trade's cash and investment legs.
#[derive(DbFromRow)]
pub(super) struct Movement {
    pub account_id: i64,
    pub date: NaiveDate,
    pub amount: Decimal,
    native_currency: String,
    category_id: Option<i64>,
    pub external_id: Option<String>,
    personal_share_percent: Option<Decimal>,
}

impl Movement {
    pub fn category<'a>(&self, refs: &'a Refs) -> Option<&'a Category> {
        self.category_id.and_then(|id| refs.by_id(id))
    }

    pub fn is_transfer(&self, refs: &Refs) -> bool {
        self.category(refs)
            .is_some_and(|c| c.kind == CategoryKind::Transfer)
    }

    /// What the row adds to spending, None when it is income. A credit in an EXPENSE category is a
    /// refund: it takes its amount off that category, as the envelopes do.
    pub fn spent(&self, refs: &Refs) -> Option<Decimal> {
        let refund = || {
            self.category(refs)
                .is_some_and(|c| c.kind == CategoryKind::Expense)
        };
        (self.amount < Decimal::ZERO || (self.amount > Decimal::ZERO && refund()))
            .then(|| super::jdec::negate(self.amount))
    }
}

pub(super) enum Selection {
    All,
    Transfers,
}

pub(super) async fn movements(
    state: &AppState,
    member_id: i64,
    from: NaiveDate,
    to: NaiveDate,
    selection: Selection,
) -> sqlx::Result<(Vec<Movement>, Refs)> {
    let (account_ids, shares) = visible_account_shares(&state.db, member_id).await?;
    if account_ids.is_empty() {
        return Ok((Vec::new(), Refs::empty()));
    }
    const FIELDS: &str = "t.account_id, t.date, t.amount, t.native_currency, t.category_id, t.external_id, t.personal_share_percent";
    let sql = match selection {
        Selection::All => format!(
            "SELECT {FIELDS} {} WHERE t.account_id = ANY($1) AND a.hidden = false AND t.budget_neutral = false \
             AND t.date BETWEEN $2 AND $3 ORDER BY t.date, t.id",
            member_join()
        ),
        // Keep the transfer query's original order. Ties in the diagram retain insertion order.
        Selection::Transfers => format!(
            "SELECT {FIELDS} {} JOIN category c ON c.id = t.category_id WHERE t.account_id = ANY($1) AND a.hidden = false \
             AND t.budget_neutral = false AND c.kind = 'TRANSFER'::category_kind AND t.date BETWEEN $2 AND $3",
            member_join()
        ),
    };
    let mut rows = crate::db::query_as::<Movement>(&sql)
        .bind(&account_ids)
        .bind(from)
        .bind(to)
        .fetch_all(&state.db)
        .await?;
    let today = state.clock.today();
    for row in &mut rows {
        // Convert before aggregation. Rounding a whole currency subtotal can change cents.
        let eur = amount_in_eur(
            &*state.ledger.prices,
            today,
            row.amount,
            &row.native_currency,
        )
        .await;
        let account_share = shares.get(&row.account_id).copied().unwrap_or_default();
        let share = effective_share(row.personal_share_percent, account_share);
        row.amount = weigh_eur(eur, share);
    }
    let refs = Refs::from_ids(
        &state.db,
        rows.iter().map(|t| t.account_id).collect(),
        rows.iter().filter_map(|t| t.category_id).collect(),
    )
    .await?;
    Ok((rows, refs))
}

/// sumByCategoryIdInAndDateBetween: the signed sum over categories within [from, to], in euros,
/// weighted by `member_id`'s ownership share of each account.
pub async fn sum_by_categories_between(
    db: &Db,
    prices: &dyn PriceRead,
    today: NaiveDate,
    member_id: i64,
    category_ids: &[i64],
    from: NaiveDate,
    to: NaiveDate,
) -> sqlx::Result<Decimal> {
    let sums =
        sums_by_categories_between(db, prices, today, member_id, category_ids, from, to).await?;
    Ok(sums.values().copied().sum())
}

/// Signed sum per category_id over categories within [from, to], in euros,
/// weighted by `member_id`'s ownership share of each account.
pub async fn sums_by_categories_between(
    db: &Db,
    prices: &dyn PriceRead,
    today: NaiveDate,
    member_id: i64,
    category_ids: &[i64],
    from: NaiveDate,
    to: NaiveDate,
) -> sqlx::Result<HashMap<i64, Decimal>> {
    if category_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let (account_ids, shares) = visible_account_shares(db, member_id).await?;
    if account_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let sql = format!(
        "SELECT t.category_id, t.account_id, t.native_currency, t.amount, t.personal_share_percent {} \
         WHERE t.category_id = ANY($1) AND t.account_id = ANY($2) \
         AND a.hidden = false AND t.budget_neutral = false AND t.date BETWEEN $3 AND $4",
        member_join()
    );
    let rows: Vec<(i64, i64, String, Decimal, Option<Decimal>)> = crate::db::query_as(&sql)
        .bind(category_ids)
        .bind(&account_ids)
        .bind(from)
        .bind(to)
        .fetch_all(db)
        .await?;
    let mut out: HashMap<i64, Decimal> = HashMap::new();
    for (category_id, account_id, currency, amount, personal_share) in rows {
        let eur = amount_in_eur(prices, today, amount, &currency).await;
        let account_share = shares.get(&account_id).copied().unwrap_or_default();
        let share = effective_share(personal_share, account_share);
        let weighted = weigh_eur(eur, share);
        *out.entry(category_id).or_insert(Decimal::ZERO) += weighted;
    }
    Ok(out)
}

/// Transactions in `category_ids` across the given visible accounts within [from, to], newest first.
pub(super) async fn accounts_in_categories_between<'e>(
    db: impl DbExec<'e>,
    account_ids: &[i64],
    category_ids: &[i64],
    from: NaiveDate,
    to: NaiveDate,
) -> sqlx::Result<Vec<Transaction>> {
    if account_ids.is_empty() || category_ids.is_empty() {
        return Ok(Vec::new());
    }
    crate::db::query_as::<Transaction>(&format!(
        "SELECT {TX} {} WHERE t.account_id = ANY($1) AND a.hidden = false AND t.budget_neutral = false \
         AND t.category_id = ANY($2) AND t.date BETWEEN $3 AND $4 ORDER BY t.date DESC, t.id DESC",
        member_join()
    ))
    .bind(account_ids)
    .bind(category_ids)
    .bind(from)
    .bind(to)
    .fetch_all(db)
    .await
}

/// findByMemberIdAndCategoryIdInAndDateBetween: newest first.
pub async fn member_in_categories_between<'e>(
    db: impl DbExec<'e>,
    member_id: i64,
    category_ids: &[i64],
    from: NaiveDate,
    to: NaiveDate,
) -> sqlx::Result<Vec<Transaction>> {
    crate::db::query_as::<Transaction>(&format!(
        "SELECT {TX} {} WHERE a.member_id = $1 AND a.hidden = false AND t.budget_neutral = false \
         AND t.category_id = ANY($2) AND t.date BETWEEN $3 AND $4 ORDER BY t.date DESC, t.id DESC",
        member_join()
    ))
    .bind(member_id)
    .bind(category_ids)
    .bind(from)
    .bind(to)
    .fetch_all(db)
    .await
}

/// findUncategorizedByMemberId: the categorization queue, rows with no managed category yet on
/// visible accounts, newest first. A hidden account counts nowhere in the budget, so a category
/// on its rows would move no figure (#838).
pub async fn uncategorized<'e>(
    db: impl DbExec<'e>,
    member_id: i64,
) -> sqlx::Result<Vec<Transaction>> {
    crate::db::query_as::<Transaction>(&format!(
        "SELECT {TX} {} WHERE a.member_id = $1 AND a.hidden = false AND t.category_id IS NULL \
         AND t.budget_neutral = false ORDER BY t.date DESC, t.id DESC",
        member_join()
    ))
    .bind(member_id)
    .fetch_all(db)
    .await
}

/// findChangeable: rows on visible accounts a new rule could change (no category, or one not set
/// by hand).
pub async fn changeable<'e>(db: impl DbExec<'e>, member_id: i64) -> sqlx::Result<Vec<Transaction>> {
    crate::db::query_as::<Transaction>(&format!(
        "SELECT {TX} {} WHERE a.member_id = $1 AND a.hidden = false \
         AND (t.category_id IS NULL OR t.category_manual = false) \
         AND t.budget_neutral = false ORDER BY t.date DESC, t.id DESC",
        member_join()
    ))
    .bind(member_id)
    .fetch_all(db)
    .await
}

/// searchByMember: hidden accounts are skipped unless asked for by id.
pub async fn search<'e>(
    db: impl DbExec<'e>,
    member_id: i64,
    from: NaiveDate,
    to: NaiveDate,
    account_id: Option<i64>,
    category_id: Option<i64>,
) -> sqlx::Result<Vec<Transaction>> {
    crate::db::query_as::<Transaction>(&format!(
        "SELECT {TX} {} WHERE a.member_id = $1 AND t.budget_neutral = false AND t.date BETWEEN $2 AND $3 \
         AND (($4::bigint IS NULL AND a.hidden = false) OR t.account_id = $4) \
         AND ($5::bigint IS NULL OR t.category_id = $5) ORDER BY t.date DESC, t.id DESC",
        member_join()
    ))
    .bind(member_id)
    .bind(from)
    .bind(to)
    .bind(account_id)
    .bind(category_id)
    .fetch_all(db)
    .await
}

/// findRecentCategorizedByMemberId: the newest labelled, categorized rows (AI few-shot examples).
pub async fn recent_categorized<'e>(
    db: impl DbExec<'e>,
    member_id: i64,
    limit: i64,
) -> sqlx::Result<Vec<Transaction>> {
    crate::db::query_as::<Transaction>(&format!(
        "SELECT {TX} {} WHERE a.member_id = $1 AND t.category_id IS NOT NULL AND t.merchant_label IS NOT NULL \
         AND t.budget_neutral = false ORDER BY t.date DESC, t.id DESC LIMIT $2",
        member_join()
    ))
    .bind(member_id)
    .bind(limit)
    .fetch_all(db)
    .await
}

/// Writes what the categorization pipeline sets on a stored row.
pub async fn save_categorization<'e>(db: impl DbExec<'e>, tx: &Transaction) -> sqlx::Result<()> {
    crate::db::query(
        "UPDATE \"transaction\" SET merchant_label = $2, merchant_brand_id = $3, category_id = $4, \
         category_manual = $5, ai_suggested_category_id = $6, ai_confidence = $7 WHERE id = $1",
    )
    .bind(tx.id)
    .bind(&tx.merchant_label)
    .bind(tx.merchant_brand_id)
    .bind(tx.category_id)
    .bind(tx.category_manual)
    .bind(tx.ai_suggested_category_id)
    .bind(tx.ai_confidence)
    .execute(db)
    .await?;
    Ok(())
}

/// Categories by id, whoever owns them (a transaction's category is read through its id).
pub async fn categories_by_ids<'e>(
    db: impl DbExec<'e>,
    ids: &[i64],
) -> sqlx::Result<HashMap<i64, Category>> {
    let rows: Vec<Category> = crate::db::query_as::<Category>(&format!(
        "SELECT {CATEGORY} FROM category c WHERE c.id = ANY($1)"
    ))
    .bind(ids)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|c| (c.id, c)).collect())
}

/// findAllByMemberIdAndParentIdOrderBySortOrderAscIdAsc (archived children included).
pub async fn children<'e>(
    db: impl DbExec<'e>,
    member_id: i64,
    parent_id: i64,
) -> sqlx::Result<Vec<Category>> {
    crate::db::query_as::<Category>(&format!(
        "SELECT {CATEGORY} FROM category c WHERE c.member_id = $1 AND c.parent_id = $2 ORDER BY c.sort_order, c.id"
    ))
    .bind(member_id)
    .bind(parent_id)
    .fetch_all(db)
    .await
}

pub use categorize::category_of_member;

/// The accounts and categories a list of rows points at.
pub struct Refs {
    pub accounts: HashMap<i64, Account>,
    pub categories: HashMap<i64, Category>,
}

impl Refs {
    pub fn empty() -> Self {
        Self {
            accounts: HashMap::new(),
            categories: HashMap::new(),
        }
    }

    pub async fn load(db: &Db, rows: &[Transaction]) -> sqlx::Result<Self> {
        Self::from_ids(
            db,
            rows.iter().map(|t| t.account_id).collect(),
            rows.iter().filter_map(|t| t.category_id).collect(),
        )
        .await
    }

    async fn from_ids(
        db: &Db,
        mut account_ids: Vec<i64>,
        mut category_ids: Vec<i64>,
    ) -> sqlx::Result<Self> {
        account_ids.sort_unstable();
        account_ids.dedup();
        category_ids.sort_unstable();
        category_ids.dedup();
        let accounts = accounts::find_by_ids(db, &account_ids)
            .await?
            .into_iter()
            .map(|a| (a.id, a))
            .collect();
        let mut categories = categories_by_ids(db, &category_ids).await?;
        let parent_ids: Vec<i64> = categories
            .values()
            .filter_map(|c| c.parent_id)
            .filter(|id| !categories.contains_key(id))
            .collect();
        if !parent_ids.is_empty() {
            categories.extend(categories_by_ids(db, &parent_ids).await?);
        }
        Ok(Self {
            accounts,
            categories,
        })
    }

    pub fn account(&self, tx: &Transaction) -> Option<&Account> {
        self.accounts.get(&tx.account_id)
    }

    pub fn category(&self, tx: &Transaction) -> Option<&Category> {
        tx.category_id.and_then(|id| self.categories.get(&id))
    }

    pub fn by_id(&self, id: i64) -> Option<&Category> {
        self.categories.get(&id)
    }

    /// TransactionResponse.from, without a peer-loan link. Returns None if the row's account was
    /// soft-deleted after the transactions were loaded.
    pub fn response(&self, tx: &Transaction) -> Option<TransactionResponse> {
        let account = self.account(tx)?;
        Some(TransactionResponse::from_row(
            tx,
            &account.name,
            self.category(tx).map(|c| c.name.clone()),
            None,
        ))
    }
}

/// The member's rows with the given ids (findAllByIdInAndAccountMemberId).
pub async fn member_rows_by_ids<'e>(
    db: impl DbExec<'e>,
    ids: &[i64],
    member_id: i64,
) -> sqlx::Result<Vec<Transaction>> {
    crate::db::query_as::<Transaction>(&format!(
        "SELECT {TX} FROM \"transaction\" t WHERE t.id = ANY($1) \
         AND EXISTS (SELECT 1 FROM account a WHERE a.id = t.account_id AND a.member_id = $2 AND a.deleted_at IS NULL) \
         ORDER BY t.id"
    ))
    .bind(ids)
    .bind(member_id)
    .fetch_all(db)
    .await
}

/// The value of a NUMERIC(p, scale) column as JDBC reads it: sqlx decodes a zero without its
/// scale (0.00 comes back as 0).
pub fn column_scale(value: Decimal, scale: u32) -> Decimal {
    let mut v = value;
    if v.is_zero() {
        v.rescale(scale);
    }
    v
}
