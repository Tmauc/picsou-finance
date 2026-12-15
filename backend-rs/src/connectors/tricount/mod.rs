//! Native pure-HTTP Tricount connector: preview, connect, 3-pass bank matching,
//! co-payer budget-only account sync, manual review queue, and settlement neutralization.

pub mod client;
pub mod matching;

use std::collections::{BTreeMap, HashMap, HashSet};

use axum::extract::{RawQuery, State};
use axum::http::StatusCode;
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::accounts::query::Params;
use crate::auth::Auth;
use crate::db::{self, AsDbHandle, DbExec, DbFromRow, DbHandle};
use crate::error::{AppError, AppResult};
use crate::http::json::{Errors, Json, Path, Validate};
use crate::ledger::decimal::{HALF_UP, set_scale};
use crate::ledger::model::{AccountType, Category, CategoryKind, NewTransaction, Transaction};
use crate::ledger::prices::{PriceNeeds, PriceRead};
use crate::ledger::sidecar::{SourceSyncResult, SyncStatus};
use crate::ledger::{access, accounts, categorize, transactions};
use crate::routes::Routes;

use self::client::{ParsedRegistry, extract_public_key, fetch_registry};
use self::matching::{
    BankCandidate, MatchOutcome, SettlementCandidate, SettlementDirection, SplitLeg,
    compute_personal_share_percent, match_entry, match_settlement, match_split_payment,
    rank_review_candidates,
};

pub const SOURCE: &str = "tricount";
pub const TRICOUNT_PROVIDER: &str = "Tricount";
const TRICOUNT_ACCOUNT_COLOR: &str = "#0ea5e9";

pub fn register(routes: &mut Routes) {
    routes
        .post("/api/tricount/preview", preview)
        .get("/api/tricount/connections", list_connections)
        .post("/api/tricount/connections", create_connection)
        .post(
            "/api/tricount/connections/{id}/sync",
            sync_connection_handler,
        )
        .get("/api/tricount/connections/{id}/review", review_entries)
        .get("/api/tricount/connections/{id}/entries", list_entries)
        .get(
            "/api/tricount/{id}/entries/{entryId}/breakdown",
            settlement_breakdown,
        )
        .get(
            "/api/tricount/entries/{entryId}/candidates",
            entry_candidates,
        )
        .post("/api/tricount/entries/{entryId}/match", manual_match_entry)
        .post("/api/tricount/entries/{entryId}/unlink", unlink_entry)
        .post("/api/tricount/entries/{entryId}/ignore", ignore_entry)
        .delete("/api/tricount/connections/{id}", delete_connection);
}

#[derive(Debug, Clone, DbFromRow)]
struct ConnectionRow {
    id: i64,
    member_id: i64,
    public_key: String,
    title: String,
    currency: String,
    self_alias: String,
    budget_account_id: Option<i64>,
    auto_neutralize_settlements: bool,
    last_synced_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, DbFromRow)]
struct EntryDetailRow {
    id: i64,
    external_uuid: String,
    entry_date: NaiveDate,
    entry_type: String,
    description: String,
    payer_name: String,
    total_amount: Decimal,
    currency: String,
    self_share: Decimal,
    other_share: Decimal,
    match_status: String,
    matched_transaction_id: Option<i64>,
    split_transaction_id: Option<i64>,
    match_score: Option<i32>,
}

#[derive(Debug, Clone, DbFromRow)]
struct LinkedTxRow {
    id: i64,
    account_id: i64,
    account_name: String,
    date: NaiveDate,
    description: String,
    merchant_label: Option<String>,
    amount: Decimal,
    native_currency: String,
    personal_share_percent: Option<Decimal>,
}

#[derive(Debug, Clone, DbFromRow)]
struct EntryWithBudgetAccountRow {
    id: i64,
    entry_date: NaiveDate,
    description: String,
    total_amount: Decimal,
    currency: String,
    other_share: Decimal,
    match_status: String,
    matched_transaction_id: Option<i64>,
    split_transaction_id: Option<i64>,
    budget_account_id: Option<i64>,
}

#[derive(Debug, Clone, DbFromRow)]
struct EntryRow {
    id: i64,
    external_uuid: String,
    entry_date: NaiveDate,
    description: String,
    payer_name: String,
    total_amount: Decimal,
    currency: String,
    self_share: Decimal,
    other_share: Decimal,
    match_status: String,
    matched_transaction_id: Option<i64>,
    split_transaction_id: Option<i64>,
    match_score: Option<i32>,
}

#[derive(Debug, Clone, DbFromRow)]
struct BreakdownEntryRow {
    id: i64,
    entry_date: NaiveDate,
    entry_type: String,
    description: String,
    payer_name: String,
    total_amount: Decimal,
    currency: String,
    self_share: Decimal,
    other_share: Decimal,
    match_status: String,
    matched_transaction_id: Option<i64>,
    created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, DbFromRow)]
struct SettlementTxRow {
    id: i64,
    date: NaiveDate,
    amount: Decimal,
    native_currency: String,
    description: String,
    merchant_label: Option<String>,
    counterparty: Option<String>,
    category_id: Option<i64>,
    personal_share_percent: Option<Decimal>,
    personal_share_manual: bool,
    budget_neutral: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreviewRequest {
    url_or_key: Option<String>,
}

impl Validate for PreviewRequest {
    fn validate(&self, errors: &mut Errors) {
        errors.not_blank("urlOrKey", self.url_or_key.as_deref());
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PreviewResponse {
    public_key: String,
    title: String,
    currency: String,
    members: Vec<String>,
    entry_count: usize,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateConnectionRequest {
    url_or_key: Option<String>,
    self_alias: Option<String>,
    #[serde(default)]
    auto_neutralize_settlements: Option<bool>,
}

impl Validate for CreateConnectionRequest {
    fn validate(&self, errors: &mut Errors) {
        errors
            .not_blank("urlOrKey", self.url_or_key.as_deref())
            .not_blank("selfAlias", self.self_alias.as_deref())
            .size("selfAlias", self.self_alias.as_deref(), 1, 120);
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManualMatchRequest {
    transaction_id: Option<i64>,
}

impl Validate for ManualMatchRequest {
    fn validate(&self, errors: &mut Errors) {
        errors.not_null("transactionId", self.transaction_id.as_ref());
    }
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionDto {
    id: i64,
    public_key: String,
    title: String,
    currency: String,
    self_alias: String,
    budget_account_id: Option<i64>,
    auto_neutralize_settlements: bool,
    last_synced_at: Option<DateTime<Utc>>,
    matched_count: i64,
    co_payer_imported_count: i64,
    needs_review_count: i64,
    settlement_count: i64,
    ignored_count: i64,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SyncSummaryDto {
    connection: ConnectionDto,
    matched_exact: usize,
    matched_fuzzy: usize,
    co_payer_imported: usize,
    needs_review: usize,
    settlements_neutralized: usize,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct MatchedTransactionDto {
    id: i64,
    account_id: i64,
    account_name: String,
    date: NaiveDate,
    description: String,
    merchant_label: Option<String>,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    amount: Decimal,
    currency: String,
    #[serde(with = "rust_decimal::serde::arbitrary_precision_option")]
    personal_share_percent: Option<Decimal>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct EntryCountsDto {
    all: i64,
    needs_review: i64,
    matched: i64,
    co_payer_imported: i64,
    settlement: i64,
    ignored: i64,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct EntryDetailDto {
    id: i64,
    external_uuid: String,
    entry_date: NaiveDate,
    entry_type: String,
    description: String,
    payer_name: String,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    total_amount: Decimal,
    currency: String,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    self_share: Decimal,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    other_share: Decimal,
    match_status: String,
    match_score: Option<i32>,
    matched_transaction: Option<MatchedTransactionDto>,
    /// The bank leg of an expense paid partly by meal voucher (`matched_transaction`).
    split_transaction: Option<MatchedTransactionDto>,
    candidates: Vec<ReviewCandidateDto>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct EntriesListResponse {
    counts: EntryCountsDto,
    entries: Vec<EntryDetailDto>,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SettlementSummaryDto {
    id: i64,
    entry_date: NaiveDate,
    description: String,
    payer_name: String,
    direction: String,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    amount: Decimal,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    signed_amount: Decimal,
    currency: String,
    matched_transaction: Option<MatchedTransactionDto>,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SettlementBreakdownItemDto {
    entry_id: i64,
    entry_date: NaiveDate,
    entry_type: String,
    description: String,
    payer_name: String,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    total_amount: Decimal,
    currency: String,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    self_share: Decimal,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    other_share: Decimal,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    share_percent: Decimal,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    signed_impact: Decimal,
    direction: String,
    match_status: String,
    matched_transaction: Option<MatchedTransactionDto>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SettlementBreakdownResponse {
    settlement: SettlementSummaryDto,
    period_start: Option<NaiveDate>,
    period_end: NaiveDate,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    total_credited_to_you: Decimal,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    total_paid_by_copayer: Decimal,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    period_net: Decimal,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    carryover_delta: Decimal,
    items: Vec<SettlementBreakdownItemDto>,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReviewCandidateDto {
    transaction_id: i64,
    account_id: i64,
    account_name: String,
    date: NaiveDate,
    description: String,
    merchant_label: Option<String>,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    amount: Decimal,
    currency: String,
    score: i32,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    resulting_personal_share_percent: Decimal,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    resulting_personal_amount: Decimal,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReviewItemDto {
    entry_id: i64,
    external_uuid: String,
    entry_date: NaiveDate,
    description: String,
    payer_name: String,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    total_amount: Decimal,
    currency: String,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    self_share: Decimal,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    other_share: Decimal,
    candidates: Vec<ReviewCandidateDto>,
}

fn tricount_base_url(state: &AppState) -> &str {
    state.config.sync_url("tricount-api")
}

async fn to_eur(
    prices: &dyn PriceRead,
    today: NaiveDate,
    amount: Decimal,
    currency: &str,
) -> Decimal {
    let cur = currency.trim();
    if cur.is_empty() || cur.eq_ignore_ascii_case("EUR") {
        amount
    } else {
        prices
            .to_eur(Some(amount), cur, None, today)
            .await
            .round_dp(2)
    }
}

async fn load_connection(db: impl DbExec<'_>, id: i64, member_id: i64) -> AppResult<ConnectionRow> {
    db::query_as(
        "SELECT id, member_id, public_key, title, currency, self_alias, budget_account_id, \
         auto_neutralize_settlements, last_synced_at \
         FROM tricount_connection WHERE id = $1 AND member_id = $2",
    )
    .bind(id)
    .bind(member_id)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| AppError::NotFound("Tricount connection not found".to_owned()))
}

async fn build_connection_dto(
    conn: &mut DbHandle<'_>,
    row: &ConnectionRow,
) -> AppResult<ConnectionDto> {
    let counts: Vec<(String, i64)> = db::query_as(
        "SELECT match_status, COUNT(*) FROM tricount_entry WHERE connection_id = $1 GROUP BY match_status",
    )
    .bind(row.id)
    .fetch_all(&mut *conn)
    .await?;
    let mut matched = 0;
    let mut co_payer = 0;
    let mut needs_review = 0;
    let mut settlements = 0;
    let mut ignored = 0;
    for (status, count) in counts {
        match status.as_str() {
            "MATCHED_EXACT" | "MATCHED_FUZZY" | "MATCHED_MANUAL" => matched += count,
            "IMPORTED_CO_PAYER" => co_payer += count,
            "NEEDS_REVIEW" => needs_review += count,
            "SETTLEMENT" => settlements += count,
            "IGNORED" => ignored += count,
            _ => {}
        }
    }
    Ok(ConnectionDto {
        id: row.id,
        public_key: row.public_key.clone(),
        title: row.title.clone(),
        currency: row.currency.clone(),
        self_alias: row.self_alias.clone(),
        budget_account_id: row.budget_account_id,
        auto_neutralize_settlements: row.auto_neutralize_settlements,
        last_synced_at: row.last_synced_at,
        matched_count: matched,
        co_payer_imported_count: co_payer,
        needs_review_count: needs_review,
        settlement_count: settlements,
        ignored_count: ignored,
    })
}

/// Where a connected Tricount stands, for the couple cockpit.
#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bridge {
    pub connection_id: i64,
    pub title: String,
    /// In euros: above zero the others owe the member, below the member owes them.
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    pub balance: Decimal,
    pub needs_review: usize,
    pub last_synced_at: Option<DateTime<Utc>>,
}

#[derive(DbFromRow)]
struct BridgeEntryRow {
    connection_id: i64,
    entry_type: String,
    payer_name: String,
    total_amount: Decimal,
    currency: String,
    self_share: Decimal,
    match_status: String,
}

/// The balance is what the member paid less what was bought for them, an income the other way
/// round. A reimbursement is an entry like any other: whoever gets it is its only beneficiary.
pub async fn bridges(state: &AppState, member_id: i64) -> AppResult<Vec<Bridge>> {
    let mut conn = state.db.pool_handle();
    let connections: Vec<ConnectionRow> = db::query_as(
        "SELECT id, member_id, public_key, title, currency, self_alias, budget_account_id, \
         auto_neutralize_settlements, last_synced_at \
         FROM tricount_connection WHERE member_id = $1 ORDER BY created_at, id",
    )
    .bind(member_id)
    .fetch_all(&mut conn)
    .await?;
    let entries: Vec<BridgeEntryRow> = db::query_as(
        "SELECT e.connection_id, e.entry_type, e.payer_name, e.total_amount, e.currency, \
         e.self_share, e.match_status FROM tricount_entry e \
         JOIN tricount_connection c ON c.id = e.connection_id WHERE c.member_id = $1",
    )
    .bind(member_id)
    .fetch_all(&mut conn)
    .await?;
    let mut out = Vec::with_capacity(connections.len());
    for connection in connections {
        let self_norm = client::normalize_alias(&connection.self_alias);
        let mut balance = Decimal::ZERO;
        let mut needs_review = 0;
        for e in entries.iter().filter(|e| e.connection_id == connection.id) {
            let paid = if client::normalize_alias(&e.payer_name) == self_norm {
                e.total_amount
            } else {
                Decimal::ZERO
            };
            let mut impact = paid - e.self_share;
            if e.entry_type.eq_ignore_ascii_case("INCOME") {
                impact = -impact;
            }
            balance += to_eur(
                &*state.ledger.prices,
                state.clock.today(),
                impact,
                &e.currency,
            )
            .await;
            needs_review += usize::from(e.match_status == "NEEDS_REVIEW");
        }
        out.push(Bridge {
            connection_id: connection.id,
            title: connection.title,
            balance: set_scale(balance, 2, HALF_UP),
            needs_review,
            last_synced_at: connection.last_synced_at,
        });
    }
    Ok(out)
}

async fn preview(
    State(state): State<AppState>,
    _auth: Auth,
    Json(req): Json<PreviewRequest>,
) -> AppResult<axum::Json<PreviewResponse>> {
    let raw = req.url_or_key.as_deref().unwrap_or_default();
    let key = extract_public_key(raw)?;
    let reg = fetch_registry(tricount_base_url(&state), &key).await?;
    Ok(axum::Json(PreviewResponse {
        public_key: reg.public_key,
        title: reg.title,
        currency: reg.currency,
        members: reg.members,
        entry_count: reg.entries.len(),
    }))
}

async fn list_connections(
    State(state): State<AppState>,
    auth: Auth,
) -> AppResult<axum::Json<Vec<ConnectionDto>>> {
    let mut conn = state.db.pool_handle();
    let rows: Vec<ConnectionRow> = db::query_as(
        "SELECT id, member_id, public_key, title, currency, self_alias, budget_account_id, \
         auto_neutralize_settlements, last_synced_at \
         FROM tricount_connection WHERE member_id = $1 ORDER BY created_at, id",
    )
    .bind(auth.member_id)
    .fetch_all(&mut conn)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        out.push(build_connection_dto(&mut conn, row).await?);
    }
    Ok(axum::Json(out))
}
async fn create_connection(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<CreateConnectionRequest>,
) -> AppResult<(StatusCode, axum::Json<SyncSummaryDto>)> {
    let raw = req.url_or_key.as_deref().unwrap_or_default();
    let key = extract_public_key(raw)?;
    let self_alias = req
        .self_alias
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_owned();
    let auto_neutralize = req.auto_neutralize_settlements.unwrap_or(true);

    // Fetch registry BEFORE opening any DB write transaction (SQLite one-writer rule).
    let reg = fetch_registry(tricount_base_url(&state), &key).await?;
    prefetch_registry_currencies(&state, &reg).await;

    let now = state.clock.now();
    let mut tx = state.db.begin().await?;

    // Check uniqueness per member cleanly before inserting.
    let exists: bool = db::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM tricount_connection WHERE member_id = $1 AND public_key = $2)",
    )
    .bind(auth.member_id)
    .bind(&reg.public_key)
    .fetch_one(&mut tx)
    .await?;
    if exists {
        return Err(AppError::status(
            StatusCode::CONFLICT,
            "This Tricount is already connected",
        ));
    }

    // Create dedicated budget-only checking account (`exclude_from_net_worth = true`).
    let mut acct_draft = accounts::NewAccount::new(
        auth.member_id,
        format!("Tricount — {}", reg.title),
        AccountType::Checking,
    );
    acct_draft.provider = Some(TRICOUNT_PROVIDER.to_owned());
    acct_draft.currency = "EUR".to_owned();
    acct_draft.is_manual = false;
    acct_draft.color = TRICOUNT_ACCOUNT_COLOR.to_owned();
    acct_draft.exclude_from_net_worth = true;
    acct_draft.external_account_id = Some(format!("tricount:{}", reg.public_key));
    let budget_account = accounts::insert(&mut tx, &acct_draft, now).await?;

    let conn_row: ConnectionRow = db::query_as(
        "INSERT INTO tricount_connection \
         (member_id, public_key, title, currency, self_alias, budget_account_id, auto_neutralize_settlements, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $8) \
         RETURNING id, member_id, public_key, title, currency, self_alias, budget_account_id, \
         auto_neutralize_settlements, last_synced_at",
    )
    .bind(auth.member_id)
    .bind(&reg.public_key)
    .bind(&reg.title)
    .bind(&reg.currency)
    .bind(&self_alias)
    .bind(budget_account.id)
    .bind(auto_neutralize)
    .bind(now)
    .fetch_one(&mut tx)
    .await?;

    tx.commit().await?;

    let summary = apply_registry_sync(&state, &conn_row, &reg).await?;
    Ok((StatusCode::CREATED, axum::Json(summary)))
}

async fn sync_connection_handler(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<i64>,
) -> AppResult<axum::Json<SyncSummaryDto>> {
    let conn_row = load_connection(&state.db, id, auth.member_id).await?;
    let reg = fetch_registry(tricount_base_url(&state), &conn_row.public_key).await?;
    prefetch_registry_currencies(&state, &reg).await;
    let summary = apply_registry_sync(&state, &conn_row, &reg).await?;
    Ok(axum::Json(summary))
}

async fn prefetch_registry_currencies(state: &AppState, reg: &ParsedRegistry) {
    let mut needs = PriceNeeds::default();
    if !reg.currency.eq_ignore_ascii_case("EUR") {
        needs.currency(&reg.currency);
    }
    for e in &reg.entries {
        if !e.currency.eq_ignore_ascii_case("EUR") {
            needs.currency(&e.currency);
        }
    }
    state
        .ledger
        .prices
        .prefetch(&needs, state.clock.today())
        .await;
}

/// Every transaction a Tricount entry of the member already explains, both legs of a split payment
/// included. `except_entry` leaves one entry out.
async fn linked_transaction_ids(
    conn: &mut DbHandle<'_>,
    member_id: i64,
    except_entry: Option<i64>,
) -> sqlx::Result<HashSet<i64>> {
    let rows: Vec<(i64, Option<i64>, Option<i64>)> = db::query_as(
        "SELECT te.id, te.matched_transaction_id, te.split_transaction_id FROM tricount_entry te \
         JOIN tricount_connection tc ON tc.id = te.connection_id \
         WHERE tc.member_id = $1",
    )
    .bind(member_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows
        .into_iter()
        .filter(|(id, ..)| Some(*id) != except_entry)
        .flat_map(|(_, matched, split)| [matched, split])
        .flatten()
        .collect())
}

/// Loads eligible unlinked personal bank expense transactions for matching.
/// Excludes hidden accounts, `budget_account_id`, co-owned accounts (`share < 100%`),
/// budget-neutral rows, and transactions already linked to another `tricount_entry`.
async fn load_eligible_candidates(
    conn: &mut DbHandle<'_>,
    prices: &dyn PriceRead,
    today: NaiveDate,
    member_id: i64,
    exclude_account_id: Option<i64>,
    already_linked_tx_ids: &HashSet<i64>,
) -> AppResult<Vec<BankCandidate>> {
    let owned = accounts::find_visible_by_member(&mut *conn, member_id).await?;
    let shares = access::shares_for(&mut *conn, &owned, member_id).await?;

    let mut account_names: HashMap<i64, String> = HashMap::new();
    let mut split_legs: HashMap<i64, SplitLeg> = HashMap::new();
    let mut eligible_account_ids: Vec<i64> = Vec::new();
    for acct in owned {
        if exclude_account_id == Some(acct.id) {
            continue;
        }
        // Only full-ownership accounts (100%): never double-weight a shared 50/50 joint account.
        let share = shares
            .get(&acct.id)
            .copied()
            .unwrap_or(Decimal::ONE_HUNDRED);
        if share < Decimal::ONE_HUNDRED {
            continue;
        }
        // Another Tricount's budget account holds what co-payers paid: no voucher there.
        if acct.exclude_from_net_worth {
            if acct.provider.as_deref() != Some(TRICOUNT_PROVIDER) {
                split_legs.insert(acct.id, SplitLeg::Voucher);
            }
        } else if matches!(
            acct.account_type,
            AccountType::Checking | AccountType::CreditCard
        ) {
            split_legs.insert(acct.id, SplitLeg::Bank);
        }
        account_names.insert(acct.id, acct.name);
        eligible_account_ids.push(acct.id);
    }
    if eligible_account_ids.is_empty() {
        return Ok(Vec::new());
    }

    let txs: Vec<Transaction> = db::query_as(&format!(
        "SELECT {} FROM \"transaction\" t \
         WHERE t.account_id = ANY($1) AND t.budget_neutral = false \
         ORDER BY t.date DESC, t.id DESC",
        crate::ledger::model::TRANSACTION_COLUMNS
    ))
    .bind(&eligible_account_ids)
    .fetch_all(&mut *conn)
    .await?;

    let categories: HashMap<i64, Category> =
        categorize::categories_of_member(&mut *conn, member_id, true)
            .await?
            .into_iter()
            .map(|c| (c.id, c))
            .collect();

    let mut out = Vec::new();
    for tx in txs {
        if tx.amount >= Decimal::ZERO {
            continue;
        }
        if already_linked_tx_ids.contains(&tx.id) {
            continue;
        }
        let eur = to_eur(prices, today, tx.amount.abs(), &tx.native_currency).await;
        let account_name = account_names
            .get(&tx.account_id)
            .cloned()
            .unwrap_or_default();
        let category = tx.category_id.and_then(|id| categories.get(&id));
        let split_leg = split_legs
            .get(&tx.account_id)
            .copied()
            .filter(|_| category.is_none_or(|c| c.kind != CategoryKind::Transfer));
        out.push(BankCandidate {
            tx_id: tx.id,
            account_id: tx.account_id,
            account_name,
            date: tx.date,
            abs_amount_eur: eur,
            raw_amount: tx.amount,
            native_currency: tx.native_currency,
            description: tx.description,
            merchant_label: tx.merchant_label,
            counterparty: tx.counterparty,
            category_slug: category.and_then(|c| c.slug.clone()),
            personal_share_manual: tx.personal_share_manual,
            split_leg,
        });
    }
    Ok(out)
}

/// Loads unlinked bank transactions across the member's visible accounts (excluding the
/// Tricount co-payer budget account) for settlement matching (both inflows and outflows).
async fn load_settlement_candidates(
    conn: &mut DbHandle<'_>,
    prices: &dyn PriceRead,
    today: NaiveDate,
    member_id: i64,
    exclude_account_id: Option<i64>,
    already_linked_tx_ids: &HashSet<i64>,
) -> AppResult<Vec<SettlementCandidate>> {
    let owned = accounts::find_visible_by_member(&mut *conn, member_id).await?;
    let acct_ids: Vec<i64> = owned
        .into_iter()
        .filter(|a| Some(a.id) != exclude_account_id)
        .map(|a| a.id)
        .collect();
    if acct_ids.is_empty() {
        return Ok(Vec::new());
    }

    let rows: Vec<SettlementTxRow> = db::query_as(
        "SELECT id, date, amount, native_currency, description, merchant_label, counterparty, \
         category_id, personal_share_percent, personal_share_manual, budget_neutral \
         FROM \"transaction\" \
         WHERE account_id = ANY($1) \
         ORDER BY date DESC, id DESC",
    )
    .bind(&acct_ids)
    .fetch_all(&mut *conn)
    .await?;

    let mut pool = Vec::with_capacity(rows.len());
    for row in rows {
        if row.amount.is_zero() || already_linked_tx_ids.contains(&row.id) {
            continue;
        }
        let abs_eur = to_eur(prices, today, row.amount.abs(), &row.native_currency).await;
        let signed_amount_eur = if row.amount.is_sign_negative() {
            -abs_eur
        } else {
            abs_eur
        };
        pool.push(SettlementCandidate {
            tx_id: row.id,
            date: row.date,
            signed_amount_eur,
            description: row.description,
            merchant_label: row.merchant_label,
            counterparty: row.counterparty,
            category_id: row.category_id,
            personal_share_percent: row.personal_share_percent,
            personal_share_manual: row.personal_share_manual,
            budget_neutral: row.budget_neutral,
        });
    }
    Ok(pool)
}

/// Neutralizes a settlement bank transaction so it counts for `0 EUR` in Budget / Cashflow
/// in both directions: sets `personal_share_percent = 0` and, if its current category is not
/// already of kind `TRANSFER`, reassigns it to the member's `TRANSFER` category (when present).
/// Never modifies transactions locked with `personal_share_manual = true`.
async fn neutralize_settlement_tx<'e>(
    tx: &mut crate::db::DbTx<'e>,
    tx_id: i64,
    current_category_id: Option<i64>,
    current_personal_share: Option<Decimal>,
    personal_share_manual: bool,
    transfer_category_ids: &HashSet<i64>,
    default_transfer_category_id: Option<i64>,
) -> sqlx::Result<bool> {
    if personal_share_manual {
        return Ok(false);
    }
    let already_transfer =
        current_category_id.is_some_and(|cid| transfer_category_ids.contains(&cid));
    let next_category_id = if already_transfer {
        None
    } else {
        default_transfer_category_id
    };
    let share_needs_update = current_personal_share != Some(Decimal::ZERO);

    if let Some(cat_id) = next_category_id {
        db::query(
            "UPDATE \"transaction\" \
             SET personal_share_percent = $2, category_id = $3, \
                 ai_suggested_category_id = NULL, ai_confidence = NULL \
             WHERE id = $1",
        )
        .bind(tx_id)
        .bind(Decimal::ZERO)
        .bind(cat_id)
        .execute(&mut *tx)
        .await?;
        Ok(true)
    } else if share_needs_update {
        db::query("UPDATE \"transaction\" SET personal_share_percent = $2 WHERE id = $1")
            .bind(tx_id)
            .bind(Decimal::ZERO)
            .execute(&mut *tx)
            .await?;
        Ok(true)
    } else {
        Ok(false)
    }
}

async fn apply_registry_sync(
    state: &AppState,
    conn_row: &ConnectionRow,
    reg: &ParsedRegistry,
) -> AppResult<SyncSummaryDto> {
    let today = state.clock.today();
    let now = state.clock.now();
    let prices = &*state.ledger.prices;

    // Pre-convert entry amounts to EUR outside the write transaction (SQLite one-writer rule).
    struct PreparedEntry {
        external_uuid: String,
        entry_date: NaiveDate,
        entry_type: String,
        description: String,
        payer_name: String,
        total_amount: Decimal,
        currency: String,
        self_share: Decimal,
        other_share: Decimal,
        total_eur: Decimal,
        self_share_eur: Decimal,
        other_share_eur: Decimal,
        paid_by_self: bool,
        copayer_names: Vec<String>,
    }

    let self_norm = client::normalize_alias(&conn_row.self_alias);
    let fallback_copayers: Vec<String> = reg
        .members
        .iter()
        .filter(|m| client::normalize_alias(m) != self_norm)
        .cloned()
        .collect();

    let mut prepared = Vec::with_capacity(reg.entries.len());
    for e in &reg.entries {
        let (self_share, other_share) = e.shares_for(&conn_row.self_alias);
        let total_eur = to_eur(prices, today, e.total_amount, &e.currency).await;
        let self_share_eur = to_eur(prices, today, self_share, &e.currency).await;
        let other_share_eur = to_eur(prices, today, other_share, &e.currency).await;
        let paid_by_self = e.is_paid_by(&conn_row.self_alias);
        let copayer_names = if !paid_by_self {
            if e.payer_name.trim().is_empty() {
                fallback_copayers.clone()
            } else {
                vec![e.payer_name.clone()]
            }
        } else {
            let recipients: Vec<String> = e
                .allocations
                .iter()
                .filter(|a| {
                    !a.share_amount.is_zero()
                        && client::normalize_alias(&a.member_name) != self_norm
                })
                .map(|a| a.member_name.clone())
                .collect();
            if recipients.is_empty() {
                fallback_copayers.clone()
            } else {
                recipients
            }
        };
        prepared.push(PreparedEntry {
            external_uuid: e.external_uuid.clone(),
            entry_date: e.entry_date,
            entry_type: e.entry_type.clone(),
            description: e.description.clone(),
            payer_name: e.payer_name.clone(),
            total_amount: e.total_amount,
            currency: e.currency.clone(),
            self_share,
            other_share,
            total_eur,
            self_share_eur,
            other_share_eur,
            paid_by_self,
            copayer_names,
        });
    }

    // Load bank candidates + member's non-budget bank txs for settlements BEFORE opening write tx.
    let mut read_conn = state.db.pool_handle();
    let linked_tx_ids: HashSet<i64> =
        linked_transaction_ids(&mut read_conn, conn_row.member_id, None).await?;

    let mut candidates = load_eligible_candidates(
        &mut read_conn,
        prices,
        today,
        conn_row.member_id,
        conn_row.budget_account_id,
        &linked_tx_ids,
    )
    .await?;

    // Load unlinked candidate bank transfers for settlement neutralization (both inflows and outflows).
    let settlement_candidates: Vec<SettlementCandidate> = if conn_row.auto_neutralize_settlements {
        load_settlement_candidates(
            &mut read_conn,
            prices,
            today,
            conn_row.member_id,
            conn_row.budget_account_id,
            &linked_tx_ids,
        )
        .await?
    } else {
        Vec::new()
    };

    // Open write transaction to apply all updates atomically.
    let mut tx = state.db.begin().await?;

    // Ensure budget account exists (or recreate if deleted/missing).
    let budget_account_id = match conn_row.budget_account_id {
        Some(aid) => {
            let alive: bool = db::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM account WHERE id = $1 AND deleted_at IS NULL)",
            )
            .bind(aid)
            .fetch_one(&mut tx)
            .await?;
            if alive { Some(aid) } else { None }
        }
        None => None,
    };
    let budget_account_id = match budget_account_id {
        Some(aid) => aid,
        None => {
            let mut acct_draft = accounts::NewAccount::new(
                conn_row.member_id,
                format!("Tricount — {}", reg.title),
                AccountType::Checking,
            );
            acct_draft.provider = Some(TRICOUNT_PROVIDER.to_owned());
            acct_draft.currency = "EUR".to_owned();
            acct_draft.is_manual = false;
            acct_draft.color = TRICOUNT_ACCOUNT_COLOR.to_owned();
            acct_draft.exclude_from_net_worth = true;
            acct_draft.external_account_id = Some(format!("tricount:{}", conn_row.public_key));
            let created = accounts::insert(&mut tx, &acct_draft, now).await?;
            created.id
        }
    };

    let cat_ctx = {
        let mut handle = tx.as_handle();
        let knowledge_base = state.ledger.knowledge_base_on(&mut handle).await?;
        categorize::load_context_on(&mut handle, knowledge_base, conn_row.member_id, now).await?
    };

    let member_categories =
        categorize::categories_of_member(&mut tx, conn_row.member_id, true).await?;
    let transfer_category_ids: HashSet<i64> = member_categories
        .iter()
        .filter(|c| c.kind == CategoryKind::Transfer)
        .map(|c| c.id)
        .collect();
    let default_transfer_category_id: Option<i64> = member_categories
        .iter()
        .find(|c| {
            c.kind == CategoryKind::Transfer
                && !c.archived
                && c.slug.as_deref() == Some(categorize::TRANSFER_SLUG)
        })
        .or_else(|| {
            member_categories
                .iter()
                .find(|c| c.kind == CategoryKind::Transfer && !c.archived)
        })
        .map(|c| c.id);

    let existing_entries: HashMap<String, EntryRow> = db::query_as::<EntryRow>(
        "SELECT id, external_uuid, entry_date, description, \
         payer_name, total_amount, currency, self_share, other_share, match_status, \
         matched_transaction_id, split_transaction_id, match_score \
         FROM tricount_entry WHERE connection_id = $1",
    )
    .bind(conn_row.id)
    .fetch_all(&mut tx)
    .await?
    .into_iter()
    .map(|e| (e.external_uuid.clone(), e))
    .collect();

    let mut matched_exact = 0usize;
    let mut matched_fuzzy = 0usize;
    let mut co_payer_imported = 0usize;
    let mut unmatched = Vec::new();
    let mut settlements_neutralized = 0usize;
    let mut claimed_tx_ids: HashSet<i64> = HashSet::new();

    // Pre-match unlinked SETTLEMENT entries before normal expenses so outgoing reimbursement wires
    // are reserved first while preserving Tricount's exact insertion order in `tricount_entry`.
    let mut prematched_settlements: HashMap<usize, matching::ScoredCandidate> = HashMap::new();
    let settlement_min = Decimal::new(5, 2); // 0.05 EUR
    if conn_row.auto_neutralize_settlements && !settlement_candidates.is_empty() {
        for (idx, entry) in prepared.iter().enumerate() {
            if entry.entry_type != "BALANCE" || entry.total_eur <= settlement_min {
                continue;
            }
            if existing_entries
                .get(&entry.external_uuid)
                .and_then(|e| e.matched_transaction_id)
                .is_some()
            {
                continue;
            }
            let available: Vec<SettlementCandidate> = settlement_candidates
                .iter()
                .filter(|c| !claimed_tx_ids.contains(&c.tx_id))
                .cloned()
                .collect();
            let direction = if entry.paid_by_self {
                SettlementDirection::Outgoing
            } else {
                SettlementDirection::Incoming
            };
            if let Some(best) = match_settlement(
                entry.entry_date,
                entry.total_eur,
                direction,
                &entry.copayer_names,
                &available,
            ) {
                claimed_tx_ids.insert(best.tx_id);
                prematched_settlements.insert(idx, best);
            }
        }
    }

    for (idx, entry) in prepared.iter().enumerate() {
        let existing = existing_entries.get(&entry.external_uuid);

        // 1. Settlement / BALANCE entry
        if entry.entry_type == "BALANCE" {
            // Preserve an existing linked bank transaction if it still exists.
            if let Some(prev) = existing
                && let Some(prev_tx_id) = prev.matched_transaction_id
            {
                let existing_bank: Option<(Option<i64>, Option<Decimal>, bool)> = db::query_as(
                    "SELECT category_id, personal_share_percent, personal_share_manual \
                     FROM \"transaction\" WHERE id = $1",
                )
                .bind(prev_tx_id)
                .fetch_optional(&mut tx)
                .await?;
                if let Some((cat_id, cur_share, is_manual)) = existing_bank {
                    claimed_tx_ids.insert(prev_tx_id);
                    if conn_row.auto_neutralize_settlements
                        && neutralize_settlement_tx(
                            &mut tx,
                            prev_tx_id,
                            cat_id,
                            cur_share,
                            is_manual,
                            &transfer_category_ids,
                            default_transfer_category_id,
                        )
                        .await?
                    {
                        settlements_neutralized += 1;
                    }
                    upsert_entry(
                        &mut tx,
                        conn_row.id,
                        &entry.external_uuid,
                        entry.entry_date,
                        &entry.entry_type,
                        &entry.description,
                        &entry.payer_name,
                        entry.total_amount,
                        &entry.currency,
                        entry.self_share,
                        entry.other_share,
                        "SETTLEMENT",
                        Some(prev_tx_id),
                        prev.match_score,
                        now,
                    )
                    .await?;
                    continue;
                }
            }

            // Otherwise use the pre-matched candidate (or try once more if an old link vanished).
            let chosen = prematched_settlements.remove(&idx).or_else(|| {
                if !conn_row.auto_neutralize_settlements || entry.total_eur <= settlement_min {
                    return None;
                }
                let available: Vec<SettlementCandidate> = settlement_candidates
                    .iter()
                    .filter(|c| !claimed_tx_ids.contains(&c.tx_id))
                    .cloned()
                    .collect();
                let direction = if entry.paid_by_self {
                    SettlementDirection::Outgoing
                } else {
                    SettlementDirection::Incoming
                };
                match_settlement(
                    entry.entry_date,
                    entry.total_eur,
                    direction,
                    &entry.copayer_names,
                    &available,
                )
                .inspect(|best| {
                    claimed_tx_ids.insert(best.tx_id);
                })
            });

            let (matched_tx_id, matched_score) = match chosen {
                Some(best) => {
                    if let Some(cand) = settlement_candidates.iter().find(|c| c.tx_id == best.tx_id)
                        && neutralize_settlement_tx(
                            &mut tx,
                            cand.tx_id,
                            cand.category_id,
                            cand.personal_share_percent,
                            cand.personal_share_manual,
                            &transfer_category_ids,
                            default_transfer_category_id,
                        )
                        .await?
                    {
                        settlements_neutralized += 1;
                    }
                    (Some(best.tx_id), Some(best.score))
                }
                None => (None, None),
            };

            upsert_entry(
                &mut tx,
                conn_row.id,
                &entry.external_uuid,
                entry.entry_date,
                &entry.entry_type,
                &entry.description,
                &entry.payer_name,
                entry.total_amount,
                &entry.currency,
                entry.self_share,
                entry.other_share,
                "SETTLEMENT",
                matched_tx_id,
                matched_score,
                now,
            )
            .await?;
            continue;
        }

        // 2. Co-payer expense (paid by someone else, with self_share > 0)
        if !entry.paid_by_self {
            if entry.self_share_eur <= Decimal::ZERO {
                upsert_entry(
                    &mut tx,
                    conn_row.id,
                    &entry.external_uuid,
                    entry.entry_date,
                    &entry.entry_type,
                    &entry.description,
                    &entry.payer_name,
                    entry.total_amount,
                    &entry.currency,
                    entry.self_share,
                    entry.other_share,
                    "IGNORED",
                    None,
                    None,
                    now,
                )
                .await?;
                continue;
            }

            let ext_id = format!("tricount:{}:{}", conn_row.id, entry.external_uuid);
            let tx_desc = if entry.payer_name.is_empty() {
                format!("{} (Tricount)", entry.description)
            } else {
                format!("{} (Tricount — {})", entry.description, entry.payer_name)
            };
            let neg_amount = -set_scale(entry.self_share_eur, 2, HALF_UP);

            let tx_id = match transactions::find_by_account_and_external_id(
                &mut tx,
                budget_account_id,
                &ext_id,
            )
            .await?
            {
                Some(mut existing_tx) => {
                    existing_tx.date = entry.entry_date;
                    existing_tx.description = tx_desc.clone();
                    existing_tx.amount = neg_amount;
                    if !existing_tx.category_manual && existing_tx.category_id.is_none() {
                        categorize::auto_categorize(&mut existing_tx, &cat_ctx);
                    }
                    db::query(
                        "UPDATE \"transaction\" SET date = $2, description = $3, amount = $4, \
                         category_id = $5, merchant_label = $6, merchant_brand_id = $7 WHERE id = $1",
                    )
                    .bind(existing_tx.id)
                    .bind(existing_tx.date)
                    .bind(&existing_tx.description)
                    .bind(existing_tx.amount)
                    .bind(existing_tx.category_id)
                    .bind(&existing_tx.merchant_label)
                    .bind(existing_tx.merchant_brand_id)
                    .execute(&mut tx)
                    .await?;
                    existing_tx.id
                }
                None => {
                    let mut new_tx = NewTransaction::new(
                        budget_account_id,
                        entry.entry_date,
                        &tx_desc,
                        neg_amount,
                    );
                    new_tx.external_id = Some(ext_id);
                    new_tx.native_currency = "EUR".to_owned();
                    new_tx.is_manual = false;
                    new_tx.budget_neutral = false;
                    categorize::auto_categorize(&mut new_tx, &cat_ctx);
                    let inserted = transactions::insert(&mut tx, &new_tx, now).await?;
                    inserted.id
                }
            };

            upsert_entry(
                &mut tx,
                conn_row.id,
                &entry.external_uuid,
                entry.entry_date,
                &entry.entry_type,
                &entry.description,
                &entry.payer_name,
                entry.total_amount,
                &entry.currency,
                entry.self_share,
                entry.other_share,
                "IMPORTED_CO_PAYER",
                Some(tx_id),
                None,
                now,
            )
            .await?;
            co_payer_imported += 1;
            continue;
        }

        // 3. Self-paid expense
        if entry.other_share_eur <= Decimal::ZERO {
            upsert_entry(
                &mut tx,
                conn_row.id,
                &entry.external_uuid,
                entry.entry_date,
                &entry.entry_type,
                &entry.description,
                &entry.payer_name,
                entry.total_amount,
                &entry.currency,
                entry.self_share,
                entry.other_share,
                "IGNORED",
                None,
                None,
                now,
            )
            .await?;
            continue;
        }

        // Preserve MATCHED_MANUAL and IGNORED decisions across re-syncs.
        if let Some(prev) = existing
            && (prev.match_status == "MATCHED_MANUAL" || prev.match_status == "IGNORED")
        {
            upsert_entry(
                &mut tx,
                conn_row.id,
                &entry.external_uuid,
                entry.entry_date,
                &entry.entry_type,
                &entry.description,
                &entry.payer_name,
                entry.total_amount,
                &entry.currency,
                entry.self_share,
                entry.other_share,
                &prev.match_status,
                prev.matched_transaction_id,
                prev.match_score,
                now,
            )
            .await?;
            continue;
        }

        // If already auto-matched to a still-existing transaction, keep the link and refresh
        // personal_share_percent only if not manually overridden.
        if let Some(prev) = existing
            && (prev.match_status == "MATCHED_EXACT" || prev.match_status == "MATCHED_FUZZY")
            && let Some(prev_tx_id) = prev.matched_transaction_id
        {
            let legs: Vec<(i64, Decimal, String, bool)> = db::query_as(
                "SELECT id, amount, native_currency, personal_share_manual FROM \"transaction\" \
                 WHERE id = $1 OR id = $2",
            )
            .bind(prev_tx_id)
            .bind(prev.split_transaction_id)
            .fetch_all(&mut tx)
            .await?;
            if legs.iter().any(|(id, ..)| *id == prev_tx_id) {
                let mut paid_eur = Decimal::ZERO;
                for (_, amount, currency, _) in &legs {
                    paid_eur += to_eur(prices, today, amount.abs(), currency).await;
                }
                let pct = compute_personal_share_percent(paid_eur, entry.other_share_eur);
                for (id, ..) in legs.iter().filter(|(.., is_manual)| !is_manual) {
                    set_personal_share(&mut tx, *id, pct).await?;
                }
                upsert_entry(
                    &mut tx,
                    conn_row.id,
                    &entry.external_uuid,
                    entry.entry_date,
                    &entry.entry_type,
                    &entry.description,
                    &entry.payer_name,
                    entry.total_amount,
                    &entry.currency,
                    entry.self_share,
                    entry.other_share,
                    &prev.match_status,
                    Some(prev_tx_id),
                    prev.match_score,
                    now,
                )
                .await?;
                if prev.match_status == "MATCHED_EXACT" {
                    matched_exact += 1;
                } else {
                    matched_fuzzy += 1;
                }
                continue;
            }
        }

        // The voucher leg of a split payment is gone: its bank leg is free again from the next sync.
        if let Some(prev) = existing
            && let Some(bank_leg) = prev.split_transaction_id
        {
            clear_orphan_transaction_share(&mut tx, bank_leg, prev.id).await?;
            set_split_transaction(&mut tx, conn_row.id, &entry.external_uuid, None).await?;
        }

        // Run passes 1 to 3 against remaining unclaimed candidates.
        let available: Vec<BankCandidate> = candidates
            .iter()
            .filter(|c| !claimed_tx_ids.contains(&c.tx_id))
            .cloned()
            .collect();
        let outcome = match_entry(
            entry.entry_date,
            &entry.description,
            entry.total_eur,
            &available,
        );

        match outcome {
            MatchOutcome::MatchedExact { tx_id, score } => {
                claimed_tx_ids.insert(tx_id);
                if let Some(cand) = candidates.iter().find(|c| c.tx_id == tx_id)
                    && !cand.personal_share_manual
                {
                    let pct =
                        compute_personal_share_percent(cand.abs_amount_eur, entry.other_share_eur);
                    set_personal_share(&mut tx, tx_id, pct).await?;
                }
                upsert_entry(
                    &mut tx,
                    conn_row.id,
                    &entry.external_uuid,
                    entry.entry_date,
                    &entry.entry_type,
                    &entry.description,
                    &entry.payer_name,
                    entry.total_amount,
                    &entry.currency,
                    entry.self_share,
                    entry.other_share,
                    "MATCHED_EXACT",
                    Some(tx_id),
                    Some(score),
                    now,
                )
                .await?;
                matched_exact += 1;
            }
            MatchOutcome::MatchedFuzzy { tx_id, score } => {
                claimed_tx_ids.insert(tx_id);
                if let Some(cand) = candidates.iter().find(|c| c.tx_id == tx_id)
                    && !cand.personal_share_manual
                {
                    let pct =
                        compute_personal_share_percent(cand.abs_amount_eur, entry.other_share_eur);
                    set_personal_share(&mut tx, tx_id, pct).await?;
                }
                upsert_entry(
                    &mut tx,
                    conn_row.id,
                    &entry.external_uuid,
                    entry.entry_date,
                    &entry.entry_type,
                    &entry.description,
                    &entry.payer_name,
                    entry.total_amount,
                    &entry.currency,
                    entry.self_share,
                    entry.other_share,
                    "MATCHED_FUZZY",
                    Some(tx_id),
                    Some(score),
                    now,
                )
                .await?;
                matched_fuzzy += 1;
            }
            MatchOutcome::NeedsReview => {
                upsert_entry(
                    &mut tx,
                    conn_row.id,
                    &entry.external_uuid,
                    entry.entry_date,
                    &entry.entry_type,
                    &entry.description,
                    &entry.payer_name,
                    entry.total_amount,
                    &entry.currency,
                    entry.self_share,
                    entry.other_share,
                    "NEEDS_REVIEW",
                    None,
                    None,
                    now,
                )
                .await?;
                unmatched.push(entry);
            }
        }
    }

    // Pass 4, once every entry had its chance at a single transaction: voucher + bank card pairs.
    let mut needs_review = 0usize;
    for entry in unmatched {
        candidates.retain(|c| !claimed_tx_ids.contains(&c.tx_id));
        let Some(pair) = match_split_payment(
            entry.entry_date,
            &entry.description,
            entry.total_eur,
            &candidates,
        ) else {
            needs_review += 1;
            continue;
        };
        let legs: Vec<&BankCandidate> = candidates
            .iter()
            .filter(|c| [pair.voucher_tx_id, pair.bank_tx_id].contains(&c.tx_id))
            .collect();
        let paid_eur: Decimal = legs.iter().map(|c| c.abs_amount_eur).sum();
        let pct = compute_personal_share_percent(paid_eur, entry.other_share_eur);
        for leg in legs.iter().filter(|c| !c.personal_share_manual) {
            set_personal_share(&mut tx, leg.tx_id, pct).await?;
        }
        claimed_tx_ids.extend([pair.voucher_tx_id, pair.bank_tx_id]);
        upsert_entry(
            &mut tx,
            conn_row.id,
            &entry.external_uuid,
            entry.entry_date,
            &entry.entry_type,
            &entry.description,
            &entry.payer_name,
            entry.total_amount,
            &entry.currency,
            entry.self_share,
            entry.other_share,
            "MATCHED_FUZZY",
            Some(pair.voucher_tx_id),
            Some(pair.score),
            now,
        )
        .await?;
        set_split_transaction(
            &mut tx,
            conn_row.id,
            &entry.external_uuid,
            Some(pair.bank_tx_id),
        )
        .await?;
        matched_fuzzy += 1;
    }

    // Update connection metadata and last_synced_at.
    let updated_row: ConnectionRow = db::query_as(
        "UPDATE tricount_connection \
         SET title = $2, currency = $3, budget_account_id = $4, last_synced_at = $5, updated_at = $5 \
         WHERE id = $1 \
         RETURNING id, member_id, public_key, title, currency, self_alias, budget_account_id, \
         auto_neutralize_settlements, last_synced_at",
    )
    .bind(conn_row.id)
    .bind(&reg.title)
    .bind(&reg.currency)
    .bind(budget_account_id)
    .bind(now)
    .fetch_one(&mut tx)
    .await?;

    // Also stamp last_synced_at on the budget-only account.
    db::query("UPDATE account SET last_synced_at = $2, updated_at = $2 WHERE id = $1")
        .bind(budget_account_id)
        .bind(now)
        .execute(&mut tx)
        .await?;

    let dto = {
        let mut handle = tx.as_handle();
        build_connection_dto(&mut handle, &updated_row).await?
    };

    tx.commit().await?;

    Ok(SyncSummaryDto {
        connection: dto,
        matched_exact,
        matched_fuzzy,
        co_payer_imported,
        needs_review,
        settlements_neutralized,
    })
}

async fn set_personal_share(db: impl DbExec<'_>, tx_id: i64, percent: Decimal) -> sqlx::Result<()> {
    db::query("UPDATE \"transaction\" SET personal_share_percent = $2 WHERE id = $1")
        .bind(tx_id)
        .bind(percent)
        .execute(db)
        .await?;
    Ok(())
}

/// The bank leg of an entry whose `matched_transaction_id` is the voucher leg. `upsert_entry`
/// leaves it as it is.
async fn set_split_transaction(
    db: impl DbExec<'_>,
    connection_id: i64,
    external_uuid: &str,
    tx_id: Option<i64>,
) -> sqlx::Result<()> {
    db::query(
        "UPDATE tricount_entry SET split_transaction_id = $3 \
         WHERE connection_id = $1 AND external_uuid = $2",
    )
    .bind(connection_id)
    .bind(external_uuid)
    .bind(tx_id)
    .execute(db)
    .await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn upsert_entry(
    db: impl DbExec<'_>,
    connection_id: i64,
    external_uuid: &str,
    entry_date: NaiveDate,
    entry_type: &str,
    description: &str,
    payer_name: &str,
    total_amount: Decimal,
    currency: &str,
    self_share: Decimal,
    other_share: Decimal,
    match_status: &str,
    matched_transaction_id: Option<i64>,
    match_score: Option<i32>,
    now: DateTime<Utc>,
) -> sqlx::Result<()> {
    db::query(
        "INSERT INTO tricount_entry \
         (connection_id, external_uuid, entry_date, entry_type, description, payer_name, \
          total_amount, currency, self_share, other_share, match_status, matched_transaction_id, \
          match_score, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $14) \
         ON CONFLICT (connection_id, external_uuid) DO UPDATE SET \
          entry_date = EXCLUDED.entry_date, \
          entry_type = EXCLUDED.entry_type, \
          description = EXCLUDED.description, \
          payer_name = EXCLUDED.payer_name, \
          total_amount = EXCLUDED.total_amount, \
          currency = EXCLUDED.currency, \
          self_share = EXCLUDED.self_share, \
          other_share = EXCLUDED.other_share, \
          match_status = EXCLUDED.match_status, \
          matched_transaction_id = EXCLUDED.matched_transaction_id, \
          match_score = EXCLUDED.match_score, \
          updated_at = EXCLUDED.updated_at",
    )
    .bind(connection_id)
    .bind(external_uuid)
    .bind(entry_date)
    .bind(entry_type)
    .bind(description)
    .bind(payer_name)
    .bind(total_amount)
    .bind(currency)
    .bind(self_share)
    .bind(other_share)
    .bind(match_status)
    .bind(matched_transaction_id)
    .bind(match_score)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

async fn review_entries(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<i64>,
) -> AppResult<axum::Json<Vec<ReviewItemDto>>> {
    let conn_row = load_connection(&state.db, id, auth.member_id).await?;
    let today = state.clock.today();
    let prices = &*state.ledger.prices;
    let mut conn = state.db.pool_handle();

    let pending: Vec<EntryRow> = db::query_as(
        "SELECT id, external_uuid, entry_date, description, \
         payer_name, total_amount, currency, self_share, other_share, match_status, \
         matched_transaction_id, split_transaction_id, match_score \
         FROM tricount_entry \
         WHERE connection_id = $1 AND match_status = 'NEEDS_REVIEW' \
         ORDER BY entry_date DESC, id DESC",
    )
    .bind(conn_row.id)
    .fetch_all(&mut conn)
    .await?;

    if pending.is_empty() {
        return Ok(axum::Json(Vec::new()));
    }

    let linked_tx_ids: HashSet<i64> =
        linked_transaction_ids(&mut conn, auth.member_id, None).await?;

    let candidates = load_eligible_candidates(
        &mut conn,
        prices,
        today,
        auth.member_id,
        conn_row.budget_account_id,
        &linked_tx_ids,
    )
    .await?;
    let cand_by_id: HashMap<i64, &BankCandidate> =
        candidates.iter().map(|c| (c.tx_id, c)).collect();

    let mut out = Vec::with_capacity(pending.len());
    for entry in pending {
        let total_eur = to_eur(prices, today, entry.total_amount, &entry.currency).await;
        let other_eur = to_eur(prices, today, entry.other_share, &entry.currency).await;
        let ranked = rank_review_candidates(
            entry.entry_date,
            &entry.description,
            total_eur,
            &candidates,
            3,
        );
        let cand_dtos: Vec<ReviewCandidateDto> = ranked
            .into_iter()
            .filter_map(|scored| {
                let c = cand_by_id.get(&scored.tx_id)?;
                let pct = compute_personal_share_percent(c.abs_amount_eur, other_eur);
                let resulting_personal =
                    -set_scale((c.abs_amount_eur * pct) / Decimal::ONE_HUNDRED, 2, HALF_UP);
                Some(ReviewCandidateDto {
                    transaction_id: c.tx_id,
                    account_id: c.account_id,
                    account_name: c.account_name.clone(),
                    date: c.date,
                    description: c.description.clone(),
                    merchant_label: c.merchant_label.clone(),
                    amount: c.raw_amount,
                    currency: c.native_currency.clone(),
                    score: scored.score,
                    resulting_personal_share_percent: pct,
                    resulting_personal_amount: resulting_personal,
                })
            })
            .collect();

        out.push(ReviewItemDto {
            entry_id: entry.id,
            external_uuid: entry.external_uuid,
            entry_date: entry.entry_date,
            description: entry.description,
            payer_name: entry.payer_name,
            total_amount: entry.total_amount.normalize(),
            currency: entry.currency,
            self_share: entry.self_share.normalize(),
            other_share: entry.other_share.normalize(),
            candidates: cand_dtos,
        });
    }

    Ok(axum::Json(out))
}

fn matches_status_filter(match_status: &str, filter: &str) -> bool {
    match filter {
        "ALL" => true,
        "MATCHED" => matches!(
            match_status,
            "MATCHED_EXACT" | "MATCHED_FUZZY" | "MATCHED_MANUAL"
        ),
        other => match_status == other,
    }
}

/// Resets `personal_share_percent` and `personal_share_manual` on `tx_id` when no other
/// `tricount_entry` (besides `excluded_entry_id`) still links to it.
async fn clear_orphan_transaction_share<'e>(
    db: &mut crate::db::DbTx<'e>,
    tx_id: i64,
    excluded_entry_id: i64,
) -> sqlx::Result<()> {
    let still_referenced: i64 = db::query_scalar(
        "SELECT COUNT(*) FROM tricount_entry \
         WHERE (matched_transaction_id = $1 OR split_transaction_id = $1) AND id != $2 \
           AND match_status IN ('MATCHED_EXACT', 'MATCHED_FUZZY', 'MATCHED_MANUAL')",
    )
    .bind(tx_id)
    .bind(excluded_entry_id)
    .fetch_one(&mut *db)
    .await?;
    if still_referenced == 0 {
        db::query(
            "UPDATE \"transaction\" \
             SET personal_share_percent = NULL, personal_share_manual = false \
             WHERE id = $1",
        )
        .bind(tx_id)
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}

async fn list_entries(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<i64>,
    RawQuery(query): RawQuery,
) -> AppResult<axum::Json<EntriesListResponse>> {
    let params = Params::parse(query.as_deref());
    let status_filter = params
        .string("status")
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "ALL".to_owned());
    let search_q = params
        .string("q")
        .map(|s| matching::normalize_text(&s))
        .filter(|s| !s.is_empty());

    let conn_row = load_connection(&state.db, id, auth.member_id).await?;
    let today = state.clock.today();
    let prices = &*state.ledger.prices;
    let mut conn = state.db.pool_handle();

    let all_rows: Vec<EntryDetailRow> = db::query_as(
        "SELECT id, external_uuid, entry_date, entry_type, description, \
         payer_name, total_amount, currency, self_share, other_share, match_status, \
         matched_transaction_id, split_transaction_id, match_score \
         FROM tricount_entry \
         WHERE connection_id = $1 \
         ORDER BY entry_date DESC, id DESC",
    )
    .bind(conn_row.id)
    .fetch_all(&mut conn)
    .await?;

    let mut counts = EntryCountsDto {
        all: i64::try_from(all_rows.len()).unwrap_or(0),
        needs_review: 0,
        matched: 0,
        co_payer_imported: 0,
        settlement: 0,
        ignored: 0,
    };
    for r in &all_rows {
        match r.match_status.as_str() {
            "MATCHED_EXACT" | "MATCHED_FUZZY" | "MATCHED_MANUAL" => counts.matched += 1,
            "IMPORTED_CO_PAYER" => counts.co_payer_imported += 1,
            "NEEDS_REVIEW" => counts.needs_review += 1,
            "SETTLEMENT" => counts.settlement += 1,
            "IGNORED" => counts.ignored += 1,
            _ => {}
        }
    }

    let status_rows: Vec<EntryDetailRow> = all_rows
        .into_iter()
        .filter(|r| matches_status_filter(&r.match_status, &status_filter))
        .collect();

    // Load linked transactions for all filtered entries in one query.
    let linked_ids: Vec<i64> = status_rows
        .iter()
        .flat_map(|r| [r.matched_transaction_id, r.split_transaction_id])
        .flatten()
        .collect();
    let linked_map: HashMap<i64, LinkedTxRow> = if linked_ids.is_empty() {
        HashMap::new()
    } else {
        let rows: Vec<LinkedTxRow> = db::query_as(
            "SELECT t.id, t.account_id, a.name AS account_name, t.date, t.description, \
             t.merchant_label, t.amount, t.native_currency, t.personal_share_percent \
             FROM \"transaction\" t \
             JOIN account a ON a.id = t.account_id \
             WHERE t.id = ANY($1) AND a.member_id = $2",
        )
        .bind(&linked_ids)
        .bind(auth.member_id)
        .fetch_all(&mut conn)
        .await?;
        rows.into_iter().map(|r| (r.id, r)).collect()
    };

    // Load candidate bank transactions only if any returned row is NEEDS_REVIEW.
    let has_pending = status_rows.iter().any(|r| r.match_status == "NEEDS_REVIEW");
    let candidates = if has_pending {
        let all_linked: HashSet<i64> =
            linked_transaction_ids(&mut conn, auth.member_id, None).await?;
        load_eligible_candidates(
            &mut conn,
            prices,
            today,
            auth.member_id,
            conn_row.budget_account_id,
            &all_linked,
        )
        .await?
    } else {
        Vec::new()
    };
    let cand_by_id: HashMap<i64, &BankCandidate> =
        candidates.iter().map(|c| (c.tx_id, c)).collect();

    let mut entries = Vec::with_capacity(status_rows.len());
    for entry in status_rows {
        let linked = |id: Option<i64>| id.and_then(|id| linked_map.get(&id)).map(to_matched_tx_dto);
        let matched_tx = linked(entry.matched_transaction_id);
        let split_tx = linked(entry.split_transaction_id);

        if let Some(q) = search_q.as_deref() {
            let mut haystack = format!("{} {}", entry.description, entry.payer_name);
            for mt in matched_tx.iter().chain(&split_tx) {
                haystack.push(' ');
                haystack.push_str(&mt.description);
                haystack.push(' ');
                haystack.push_str(&mt.account_name);
                if let Some(ref m) = mt.merchant_label {
                    haystack.push(' ');
                    haystack.push_str(m);
                }
            }
            if !matching::normalize_text(&haystack).contains(q) {
                continue;
            }
        }

        let entry_cands = if entry.match_status == "NEEDS_REVIEW" && !candidates.is_empty() {
            let total_eur = to_eur(prices, today, entry.total_amount, &entry.currency).await;
            let other_eur = to_eur(prices, today, entry.other_share, &entry.currency).await;
            rank_review_candidates(
                entry.entry_date,
                &entry.description,
                total_eur,
                &candidates,
                3,
            )
            .into_iter()
            .filter_map(|scored| {
                let c = cand_by_id.get(&scored.tx_id)?;
                let pct = compute_personal_share_percent(c.abs_amount_eur, other_eur);
                let resulting_personal =
                    -set_scale((c.abs_amount_eur * pct) / Decimal::ONE_HUNDRED, 2, HALF_UP);
                Some(ReviewCandidateDto {
                    transaction_id: c.tx_id,
                    account_id: c.account_id,
                    account_name: c.account_name.clone(),
                    date: c.date,
                    description: c.description.clone(),
                    merchant_label: c.merchant_label.clone(),
                    amount: c.raw_amount,
                    currency: c.native_currency.clone(),
                    score: scored.score,
                    resulting_personal_share_percent: pct,
                    resulting_personal_amount: resulting_personal,
                })
            })
            .collect()
        } else {
            Vec::new()
        };

        entries.push(EntryDetailDto {
            id: entry.id,
            external_uuid: entry.external_uuid,
            entry_date: entry.entry_date,
            entry_type: entry.entry_type,
            description: entry.description,
            payer_name: entry.payer_name,
            total_amount: entry.total_amount.normalize(),
            currency: entry.currency,
            self_share: entry.self_share.normalize(),
            other_share: entry.other_share.normalize(),
            match_status: entry.match_status,
            match_score: entry.match_score,
            matched_transaction: matched_tx,
            split_transaction: split_tx,
            candidates: entry_cands,
        });
    }

    Ok(axum::Json(EntriesListResponse { counts, entries }))
}

/// Computes `clamp((impact_abs / total_amount) * 100, 0, 100)` rounded to 2 decimal places.
fn compute_share_percent(impact_abs: Decimal, total_amount: Decimal) -> Decimal {
    if total_amount <= Decimal::ZERO {
        return Decimal::ZERO;
    }
    let pct = (impact_abs * Decimal::ONE_HUNDRED) / total_amount;
    set_scale(pct.max(Decimal::ZERO).min(Decimal::ONE_HUNDRED), 2, HALF_UP).normalize()
}

/// Deterministically sorts all entries of a Tricount connection in chronological order so that
/// consecutive settlements partition non-settlement entries with no overlap and no gap, even when
/// multiple entries share the same `entry_date`.
///
/// The Tricount bunq API returns `all_registry_entry` newest-first, so rows inserted during a bulk
/// sync carry descending `id`s for ascending dates; chronological fixtures carry ascending `id`s.
/// Detecting the insertion direction per `created_at` sync batch (with fallback to the largest
/// multi-date batch) yields a strict total order on `(entry_date, created_at, directed_id)`.
fn sort_entries_chronologically(rows: &mut [BreakdownEntryRow]) {
    let mut batches: BTreeMap<DateTime<Utc>, Vec<(NaiveDate, i64)>> = BTreeMap::new();
    for r in rows.iter() {
        batches
            .entry(r.created_at)
            .or_default()
            .push((r.entry_date, r.id));
    }

    let mut batch_newest_first: HashMap<DateTime<Utc>, bool> = HashMap::new();
    let mut largest_multi_date: (usize, bool) = (0, false);

    for (ts, items) in batches {
        let Some((min_date, _)) = items.iter().min_by_key(|(d, _)| *d) else {
            continue;
        };
        let Some((max_date, _)) = items.iter().max_by_key(|(d, _)| *d) else {
            continue;
        };
        if min_date < max_date {
            let min_date_id = items
                .iter()
                .filter(|(d, _)| d == min_date)
                .map(|(_, id)| *id)
                .min()
                .unwrap_or(0);
            let max_date_id = items
                .iter()
                .filter(|(d, _)| d == max_date)
                .map(|(_, id)| *id)
                .max()
                .unwrap_or(0);
            let is_newest_first = min_date_id > max_date_id;
            batch_newest_first.insert(ts, is_newest_first);
            if items.len() > largest_multi_date.0 {
                largest_multi_date = (items.len(), is_newest_first);
            }
        }
    }

    let default_newest_first = largest_multi_date.1;
    rows.sort_by(|a, b| {
        a.entry_date
            .cmp(&b.entry_date)
            .then_with(|| a.created_at.cmp(&b.created_at))
            .then_with(|| {
                let newest_first = batch_newest_first
                    .get(&a.created_at)
                    .copied()
                    .unwrap_or(default_newest_first);
                if newest_first {
                    b.id.cmp(&a.id)
                } else {
                    a.id.cmp(&b.id)
                }
            })
    });
}

fn to_matched_tx_dto(t: &LinkedTxRow) -> MatchedTransactionDto {
    MatchedTransactionDto {
        id: t.id,
        account_id: t.account_id,
        account_name: t.account_name.clone(),
        date: t.date,
        description: t.description.clone(),
        merchant_label: t.merchant_label.clone(),
        amount: t.amount.normalize(),
        currency: t.native_currency.clone(),
        personal_share_percent: t.personal_share_percent.map(|d| d.normalize()),
    }
}

/// Returns the itemized expense breakdown covered by a single Tricount `SETTLEMENT` entry.
async fn settlement_breakdown(
    State(state): State<AppState>,
    auth: Auth,
    Path((id, entry_id)): Path<(i64, i64)>,
) -> AppResult<axum::Json<SettlementBreakdownResponse>> {
    let conn_row = load_connection(&state.db, id, auth.member_id).await?;
    let today = state.clock.today();
    let prices = &*state.ledger.prices;
    let mut conn = state.db.pool_handle();

    let mut all_rows: Vec<BreakdownEntryRow> = db::query_as(
        "SELECT id, entry_date, entry_type, description, payer_name, total_amount, currency, \
         self_share, other_share, match_status, matched_transaction_id, created_at \
         FROM tricount_entry \
         WHERE connection_id = $1",
    )
    .bind(conn_row.id)
    .fetch_all(&mut conn)
    .await?;

    sort_entries_chronologically(&mut all_rows);

    let target_idx = all_rows
        .iter()
        .position(|r| r.id == entry_id)
        .ok_or_else(|| AppError::NotFound("Tricount entry not found".to_owned()))?;
    let target = all_rows[target_idx].clone();
    if target.match_status != "SETTLEMENT" {
        return Err(AppError::BadRequest(
            "Tricount entry is not a settlement".to_owned(),
        ));
    }

    let min_significant = Decimal::new(5, 2); // 0.05
    let prev_settlement_idx = (0..target_idx).rev().find(|&idx| {
        let row = &all_rows[idx];
        row.match_status == "SETTLEMENT" && row.total_amount > min_significant
    });

    let period_start = prev_settlement_idx.map(|idx| all_rows[idx].entry_date);
    let period_end = target.entry_date;
    let window_start = prev_settlement_idx.map_or(0, |idx| idx + 1);
    let window_rows: Vec<BreakdownEntryRow> = all_rows[window_start..target_idx]
        .iter()
        .filter(|r| r.match_status != "SETTLEMENT" && !r.entry_type.eq_ignore_ascii_case("BALANCE"))
        .cloned()
        .collect();

    // Load linked bank transactions for the settlement and all items in the window in one query.
    let mut linked_ids: Vec<i64> = window_rows
        .iter()
        .filter_map(|r| r.matched_transaction_id)
        .collect();
    if let Some(tid) = target.matched_transaction_id {
        linked_ids.push(tid);
    }
    let linked_map: HashMap<i64, LinkedTxRow> = if linked_ids.is_empty() {
        HashMap::new()
    } else {
        let rows: Vec<LinkedTxRow> = db::query_as(
            "SELECT t.id, t.account_id, a.name AS account_name, t.date, t.description, \
             t.merchant_label, t.amount, t.native_currency, t.personal_share_percent \
             FROM \"transaction\" t \
             JOIN account a ON a.id = t.account_id \
             WHERE t.id = ANY($1) AND a.member_id = $2",
        )
        .bind(&linked_ids)
        .bind(auth.member_id)
        .fetch_all(&mut conn)
        .await?;
        rows.into_iter().map(|r| (r.id, r)).collect()
    };

    let self_norm = client::normalize_alias(&conn_row.self_alias);
    let mut total_credited_to_you = Decimal::ZERO;
    let mut total_paid_by_copayer = Decimal::ZERO;
    let mut items = Vec::with_capacity(window_rows.len());

    // Iterate reverse-chronologically so the API returns items sorted by `entry_date DESC`.
    for row in window_rows.into_iter().rev() {
        let paid_by_self = client::normalize_alias(&row.payer_name) == self_norm;
        let (impact_raw, direction) = if row.entry_type.eq_ignore_ascii_case("INCOME") {
            if paid_by_self {
                (-row.other_share, "PAID_BY_COPAYER")
            } else {
                (row.self_share, "CREDITED_TO_YOU")
            }
        } else if paid_by_self {
            (row.other_share, "CREDITED_TO_YOU")
        } else {
            (-row.self_share, "PAID_BY_COPAYER")
        };

        if impact_raw.is_zero() {
            continue;
        }

        let share_percent = compute_share_percent(impact_raw.abs(), row.total_amount);
        let signed_impact = if target.currency.eq_ignore_ascii_case("EUR")
            && !row.currency.eq_ignore_ascii_case("EUR")
        {
            let abs_eur = to_eur(prices, today, impact_raw.abs(), &row.currency).await;
            if impact_raw.is_sign_negative() {
                -abs_eur
            } else {
                abs_eur
            }
        } else {
            impact_raw
        };

        if signed_impact > Decimal::ZERO {
            total_credited_to_you += signed_impact;
        } else {
            total_paid_by_copayer += signed_impact.abs();
        }

        let matched_tx = row
            .matched_transaction_id
            .and_then(|tid| linked_map.get(&tid))
            .map(to_matched_tx_dto);

        items.push(SettlementBreakdownItemDto {
            entry_id: row.id,
            entry_date: row.entry_date,
            entry_type: row.entry_type,
            description: row.description,
            payer_name: row.payer_name,
            total_amount: row.total_amount.normalize(),
            currency: row.currency,
            self_share: row.self_share.normalize(),
            other_share: row.other_share.normalize(),
            share_percent,
            signed_impact: signed_impact.normalize(),
            direction: direction.to_owned(),
            match_status: row.match_status,
            matched_transaction: matched_tx,
        });
    }

    let settlement_paid_by_self = client::normalize_alias(&target.payer_name) == self_norm;
    let settlement_direction = if settlement_paid_by_self {
        "OUTGOING"
    } else {
        "INCOMING"
    };
    let signed_settlement_amount = if settlement_paid_by_self {
        -target.total_amount
    } else {
        target.total_amount
    };

    let total_credited_to_you = set_scale(total_credited_to_you, 2, HALF_UP).normalize();
    let total_paid_by_copayer = set_scale(total_paid_by_copayer, 2, HALF_UP).normalize();
    let period_net =
        set_scale(total_credited_to_you - total_paid_by_copayer, 2, HALF_UP).normalize();
    let carryover_delta = set_scale(signed_settlement_amount - period_net, 2, HALF_UP).normalize();

    let settlement = SettlementSummaryDto {
        id: target.id,
        entry_date: target.entry_date,
        description: target.description,
        payer_name: target.payer_name,
        direction: settlement_direction.to_owned(),
        amount: target.total_amount.normalize(),
        signed_amount: signed_settlement_amount.normalize(),
        currency: target.currency,
        matched_transaction: target
            .matched_transaction_id
            .and_then(|tid| linked_map.get(&tid))
            .map(to_matched_tx_dto),
    };

    Ok(axum::Json(SettlementBreakdownResponse {
        settlement,
        period_start,
        period_end,
        total_credited_to_you,
        total_paid_by_copayer,
        period_net,
        carryover_delta,
        items,
    }))
}

/// Returns ranked + searchable bank transaction candidates for matching or remapping a single entry.
async fn entry_candidates(
    State(state): State<AppState>,
    auth: Auth,
    Path(entry_id): Path<i64>,
    RawQuery(query): RawQuery,
) -> AppResult<axum::Json<Vec<ReviewCandidateDto>>> {
    let params = Params::parse(query.as_deref());
    let search_q = params
        .string("q")
        .map(|s| matching::normalize_text(&s))
        .filter(|s| !s.is_empty());

    let today = state.clock.today();
    let prices = &*state.ledger.prices;
    let mut conn = state.db.pool_handle();

    let entry: EntryWithBudgetAccountRow = db::query_as(
        "SELECT te.id, te.entry_date, te.description, \
         te.total_amount, te.currency, te.other_share, te.match_status, \
         te.matched_transaction_id, te.split_transaction_id, tc.budget_account_id \
         FROM tricount_entry te \
         JOIN tricount_connection tc ON tc.id = te.connection_id \
         WHERE te.id = $1 AND tc.member_id = $2",
    )
    .bind(entry_id)
    .bind(auth.member_id)
    .fetch_optional(&mut conn)
    .await?
    .ok_or_else(|| AppError::NotFound("Tricount entry not found".to_owned()))?;
    let budget_account_id = entry.budget_account_id;

    // Exclude transactions linked to OTHER entries (allow seeing unlinked ones).
    let other_linked_ids: HashSet<i64> =
        linked_transaction_ids(&mut conn, auth.member_id, Some(entry.id)).await?;

    let candidates = load_eligible_candidates(
        &mut conn,
        prices,
        today,
        auth.member_id,
        budget_account_id,
        &other_linked_ids,
    )
    .await?;

    let total_eur = to_eur(prices, today, entry.total_amount, &entry.currency).await;
    let other_eur = to_eur(prices, today, entry.other_share, &entry.currency).await;

    let mut out: Vec<ReviewCandidateDto> = if let Some(q) = search_q.as_deref() {
        let mut matched: Vec<(&BankCandidate, i64)> = candidates
            .iter()
            .filter(|c| {
                let text = format!(
                    "{} {} {}",
                    c.description,
                    c.merchant_label.as_deref().unwrap_or_default(),
                    c.account_name
                );
                matching::normalize_text(&text).contains(q)
            })
            .map(|c| (c, matching::effective_day_diff(c, entry.entry_date)))
            .collect();
        matched.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.date.cmp(&a.0.date)));
        matched.truncate(15);
        matched
            .into_iter()
            .map(|(c, day_diff)| {
                let pct = compute_personal_share_percent(c.abs_amount_eur, other_eur);
                let resulting_personal =
                    -set_scale((c.abs_amount_eur * pct) / Decimal::ONE_HUNDRED, 2, HALF_UP);
                let score = (100 - (day_diff.min(20) as i32) * 3).max(10);
                ReviewCandidateDto {
                    transaction_id: c.tx_id,
                    account_id: c.account_id,
                    account_name: c.account_name.clone(),
                    date: c.date,
                    description: c.description.clone(),
                    merchant_label: c.merchant_label.clone(),
                    amount: c.raw_amount,
                    currency: c.native_currency.clone(),
                    score,
                    resulting_personal_share_percent: pct,
                    resulting_personal_amount: resulting_personal,
                }
            })
            .collect()
    } else {
        let cand_by_id: HashMap<i64, &BankCandidate> =
            candidates.iter().map(|c| (c.tx_id, c)).collect();
        let mut ranked = rank_review_candidates(
            entry.entry_date,
            &entry.description,
            total_eur,
            &candidates,
            10,
        );
        // If fewer than 5 nearby candidates were found, include closest recent expenses (±30d) so
        // the user can remap without having to type a query first.
        if ranked.len() < 5 {
            let existing: HashSet<i64> = ranked.iter().map(|r| r.tx_id).collect();
            let mut extra: Vec<(i64, i64)> = candidates
                .iter()
                .filter(|c| !existing.contains(&c.tx_id))
                .map(|c| (c.tx_id, matching::effective_day_diff(c, entry.entry_date)))
                .filter(|&(_, diff)| diff <= 30)
                .collect();
            extra.sort_by_key(|&(_, diff)| diff);
            for (tx_id, diff) in extra.into_iter().take(10 - ranked.len()) {
                ranked.push(matching::ScoredCandidate {
                    tx_id,
                    score: (30 - (diff as i32)).max(1),
                });
            }
        }
        ranked
            .into_iter()
            .filter_map(|scored| {
                let c = cand_by_id.get(&scored.tx_id)?;
                let pct = compute_personal_share_percent(c.abs_amount_eur, other_eur);
                let resulting_personal =
                    -set_scale((c.abs_amount_eur * pct) / Decimal::ONE_HUNDRED, 2, HALF_UP);
                Some(ReviewCandidateDto {
                    transaction_id: c.tx_id,
                    account_id: c.account_id,
                    account_name: c.account_name.clone(),
                    date: c.date,
                    description: c.description.clone(),
                    merchant_label: c.merchant_label.clone(),
                    amount: c.raw_amount,
                    currency: c.native_currency.clone(),
                    score: scored.score,
                    resulting_personal_share_percent: pct,
                    resulting_personal_amount: resulting_personal,
                })
            })
            .collect()
    };

    // Keep the currently matched transaction out of the remap list if already linked to this entry.
    if let Some(current_tx_id) = entry.matched_transaction_id {
        out.retain(|c| c.transaction_id != current_tx_id);
    }

    Ok(axum::Json(out))
}

async fn unlink_entry(
    State(state): State<AppState>,
    auth: Auth,
    Path(entry_id): Path<i64>,
) -> AppResult<StatusCode> {
    let now = state.clock.now();
    let mut tx = state.db.begin().await?;
    let found: Option<(i64, String, Option<i64>, Option<i64>)> = db::query_as(
        "SELECT te.id, te.match_status, te.matched_transaction_id, te.split_transaction_id \
         FROM tricount_entry te \
         JOIN tricount_connection tc ON tc.id = te.connection_id \
         WHERE te.id = $1 AND tc.member_id = $2",
    )
    .bind(entry_id)
    .bind(auth.member_id)
    .fetch_optional(&mut tx)
    .await?;
    let Some((id, status, old_tx_id, old_split_id)) = found else {
        return Err(AppError::NotFound("Tricount entry not found".to_owned()));
    };

    if matches!(status.as_str(), "IMPORTED_CO_PAYER" | "SETTLEMENT") {
        return Err(AppError::BadRequest(
            "Co-payer imported entries and settlements cannot be unlinked".to_owned(),
        ));
    }

    db::query(
        "UPDATE tricount_entry \
         SET match_status = 'NEEDS_REVIEW', matched_transaction_id = NULL, split_transaction_id = NULL, match_score = NULL, updated_at = $2 \
         WHERE id = $1",
    )
    .bind(id)
    .bind(now)
    .execute(&mut tx)
    .await?;

    if matches!(
        status.as_str(),
        "MATCHED_EXACT" | "MATCHED_FUZZY" | "MATCHED_MANUAL"
    ) {
        for old_id in [old_tx_id, old_split_id].into_iter().flatten() {
            clear_orphan_transaction_share(&mut tx, old_id, id).await?;
        }
    }

    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn manual_match_entry(
    State(state): State<AppState>,
    auth: Auth,
    Path(entry_id): Path<i64>,
    Json(req): Json<ManualMatchRequest>,
) -> AppResult<StatusCode> {
    let tx_id = req
        .transaction_id
        .ok_or_else(|| AppError::BadRequest("transactionId is required".to_owned()))?;
    let today = state.clock.today();
    let now = state.clock.now();
    let prices = &*state.ledger.prices;

    // Load entry, its connection's budget_account_id & bank transaction outside write tx to compute FX cleanly.
    let mut read_conn = state.db.pool_handle();
    let entry: EntryWithBudgetAccountRow = db::query_as(
        "SELECT te.id, te.entry_date, te.description, \
         te.total_amount, te.currency, te.other_share, te.match_status, \
         te.matched_transaction_id, te.split_transaction_id, tc.budget_account_id \
         FROM tricount_entry te \
         JOIN tricount_connection tc ON tc.id = te.connection_id \
         WHERE te.id = $1 AND tc.member_id = $2",
    )
    .bind(entry_id)
    .bind(auth.member_id)
    .fetch_optional(&mut read_conn)
    .await?
    .ok_or_else(|| AppError::NotFound("Tricount entry not found".to_owned()))?;
    let budget_account_id = entry.budget_account_id;

    let bank_tx = transactions::find_by_id_and_member(&mut read_conn, tx_id, auth.member_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Transaction not found".to_owned()))?;
    if budget_account_id == Some(bank_tx.account_id) {
        return Err(AppError::BadRequest(
            "Cannot link a self-paid Tricount entry to the Tricount co-payer account".to_owned(),
        ));
    }
    let bank_eur = to_eur(
        prices,
        today,
        bank_tx.amount.abs(),
        &bank_tx.native_currency,
    )
    .await;
    let other_eur = to_eur(prices, today, entry.other_share, &entry.currency).await;
    let pct = compute_personal_share_percent(bank_eur, other_eur);

    let mut tx = state.db.begin().await?;
    // If remapping an already-matched entry to a different transaction, reset the old transaction's share cleanly.
    if matches!(
        entry.match_status.as_str(),
        "MATCHED_EXACT" | "MATCHED_FUZZY" | "MATCHED_MANUAL"
    ) {
        for old_tx_id in [entry.matched_transaction_id, entry.split_transaction_id]
            .into_iter()
            .flatten()
            .filter(|id| *id != bank_tx.id)
        {
            clear_orphan_transaction_share(&mut tx, old_tx_id, entry.id).await?;
        }
    }

    db::query(
        "UPDATE \"transaction\" SET personal_share_percent = $2, personal_share_manual = true \
         WHERE id = $1",
    )
    .bind(bank_tx.id)
    .bind(pct)
    .execute(&mut tx)
    .await?;

    db::query(
        "UPDATE tricount_entry \
         SET match_status = 'MATCHED_MANUAL', matched_transaction_id = $2, split_transaction_id = NULL, match_score = 100, updated_at = $3 \
         WHERE id = $1",
    )
    .bind(entry.id)
    .bind(bank_tx.id)
    .bind(now)
    .execute(&mut tx)
    .await?;

    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn ignore_entry(
    State(state): State<AppState>,
    auth: Auth,
    Path(entry_id): Path<i64>,
) -> AppResult<StatusCode> {
    let now = state.clock.now();
    let mut tx = state.db.begin().await?;
    let found: Option<(i64, String, Option<i64>, Option<i64>)> = db::query_as(
        "SELECT te.id, te.match_status, te.matched_transaction_id, te.split_transaction_id \
         FROM tricount_entry te \
         JOIN tricount_connection tc ON tc.id = te.connection_id \
         WHERE te.id = $1 AND tc.member_id = $2",
    )
    .bind(entry_id)
    .bind(auth.member_id)
    .fetch_optional(&mut tx)
    .await?;
    let Some((id, old_status, old_tx_id, old_split_id)) = found else {
        return Err(AppError::NotFound("Tricount entry not found".to_owned()));
    };

    db::query(
        "UPDATE tricount_entry \
         SET match_status = 'IGNORED', matched_transaction_id = NULL, split_transaction_id = NULL, match_score = NULL, updated_at = $2 \
         WHERE id = $1",
    )
    .bind(id)
    .bind(now)
    .execute(&mut tx)
    .await?;

    if matches!(
        old_status.as_str(),
        "MATCHED_EXACT" | "MATCHED_FUZZY" | "MATCHED_MANUAL"
    ) {
        for old_id in [old_tx_id, old_split_id].into_iter().flatten() {
            clear_orphan_transaction_share(&mut tx, old_id, id).await?;
        }
    }

    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_connection(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<i64>,
    RawQuery(query): RawQuery,
) -> AppResult<StatusCode> {
    let delete_budget_account =
        Params::parse(query.as_deref()).boolean("deleteBudgetAccount", false)?;
    let now = state.clock.now();
    let mut tx = state.db.begin().await?;
    let conn_row = load_connection(&mut tx, id, auth.member_id).await?;

    db::query("DELETE FROM tricount_connection WHERE id = $1 AND member_id = $2")
        .bind(conn_row.id)
        .bind(auth.member_id)
        .execute(&mut tx)
        .await?;

    if delete_budget_account && let Some(account_id) = conn_row.budget_account_id {
        db::query(
            "UPDATE account SET deleted_at = $2, updated_at = $2 WHERE id = $1 AND member_id = $3",
        )
        .bind(account_id)
        .bind(now)
        .bind(auth.member_id)
        .execute(&mut tx)
        .await?;
    }

    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Entry point invoked by `member_sync` (scheduled sync and "sync all").
pub async fn resync_reporting(state: &AppState, member_id: i64) -> SourceSyncResult {
    let rows: Vec<ConnectionRow> = match db::query_as(
        "SELECT id, member_id, public_key, title, currency, self_alias, budget_account_id, \
         auto_neutralize_settlements, last_synced_at \
         FROM tricount_connection WHERE member_id = $1 ORDER BY id",
    )
    .bind(member_id)
    .fetch_all(&state.db)
    .await
    {
        Ok(rows) => rows,
        Err(e) => {
            tracing::error!("Could not load Tricount connections for member {member_id}: {e}");
            return SourceSyncResult {
                source: SOURCE.to_owned(),
                status: SyncStatus::Failed,
                message: "Could not load Tricount connections".to_owned(),
            };
        }
    };

    if rows.is_empty() {
        return SourceSyncResult {
            source: SOURCE.to_owned(),
            status: SyncStatus::SkippedNotConnected,
            message: "No Tricount connected".to_owned(),
        };
    }

    let mut failed = 0usize;
    for row in &rows {
        match fetch_registry(tricount_base_url(state), &row.public_key).await {
            Ok(reg) => {
                prefetch_registry_currencies(state, &reg).await;
                if let Err(e) = apply_registry_sync(state, row, &reg).await {
                    tracing::warn!("Tricount sync failed for connection {}: {e}", row.id);
                    failed += 1;
                }
            }
            Err(e) => {
                tracing::warn!("Tricount fetch failed for connection {}: {e}", row.id);
                failed += 1;
            }
        }
    }

    if failed > 0 {
        SourceSyncResult {
            source: SOURCE.to_owned(),
            status: SyncStatus::Failed,
            message: format!("{failed} of {} Tricount sync(s) failed", rows.len()),
        }
    } else {
        SourceSyncResult {
            source: SOURCE.to_owned(),
            status: SyncStatus::Synced,
            message: String::new(),
        }
    }
}
