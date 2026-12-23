//! Native pure-HTTP Tricount connector: preview, connect, 4-pass bank matching,
//! co-payer budget-only account sync, manual review queue, and settlement neutralization.

pub mod cash;
pub mod client;
pub mod matching;
pub mod shared;
pub mod swile;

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
use crate::ledger::decimal::{HALF_UP, amount_matches, set_scale};
use crate::ledger::model::{AccountType, Category, CategoryKind, NewTransaction, Transaction};
use crate::ledger::prices::{PriceNeeds, PriceRead};
use crate::ledger::sidecar::{SourceSyncResult, SyncStatus};
use crate::ledger::{access, accounts, categorize, members, transactions};
use crate::routes::Routes;

use self::client::{
    ParsedEntry, ParsedRegistry, RegistryEditor, extract_public_key, fetch_registry,
};
use self::matching::{
    BankCandidate, MatchOutcome, SettlementCandidate, SettlementDirection, SplitLeg,
    compute_personal_share_percent, is_purchase, match_entry, match_settlement,
    match_split_payment, match_swile_complement, rank_review_candidates,
};

pub const SOURCE: &str = "tricount";
pub const TRICOUNT_PROVIDER: &str = "Tricount";
const TRICOUNT_ACCOUNT_COLOR: &str = "#0ea5e9";

pub fn register(routes: &mut Routes) {
    routes
        .post("/api/tricount/preview", preview)
        .get("/api/tricount/connections", list_connections)
        .post("/api/tricount/connections", create_connection)
        .get("/api/tricount/household-available", household_available)
        .post("/api/tricount/join-household", join_household)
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
        .post(
            "/api/tricount/{id}/entries/{entryId}/apply-bank-amount",
            apply_bank_amount,
        )
        .post(
            "/api/tricount/{id}/discrepancies/apply-bulk",
            apply_bank_amounts,
        )
        .get(
            "/api/tricount/entries/{entryId}/candidates",
            entry_candidates,
        )
        .post("/api/tricount/entries/{entryId}/match", manual_match_entry)
        .post("/api/tricount/entries/{entryId}/cash", cash::pay_in_cash)
        .post("/api/cash-wallet", cash::activate)
        .post("/api/cash-wallet/count", cash::count)
        .post(
            "/api/tricount/entries/{entryId}/transactions",
            add_entry_transactions,
        )
        .delete(
            "/api/tricount/entries/{entryId}/transactions/{transactionId}",
            remove_entry_transaction,
        )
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
    entry_type: String,
    description: String,
    total_amount: Decimal,
    currency: String,
    other_share: Decimal,
    match_status: String,
    budget_account_id: Option<i64>,
}

/// A linked transaction, with what its share of the entry is computed from.
#[derive(Debug, Clone, DbFromRow)]
struct Leg {
    id: i64,
    amount: Decimal,
    native_currency: String,
    personal_share_percent: Option<Decimal>,
    personal_share_manual: bool,
}

#[derive(Debug, Clone, DbFromRow)]
struct EntryRow {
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

/// A Tricount of the household the member may join: never its key, which opens it to anybody.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct HouseholdTricountDto {
    source_connection_id: i64,
    title: String,
    currency: String,
    /// The participants nobody in the household is yet.
    participants: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JoinHouseholdRequest {
    source_connection_id: Option<i64>,
    self_alias: Option<String>,
}

impl Validate for JoinHouseholdRequest {
    fn validate(&self, errors: &mut Errors) {
        errors
            .not_null("sourceConnectionId", self.source_connection_id.as_ref())
            .not_blank("selfAlias", self.self_alias.as_deref())
            .size("selfAlias", self.self_alias.as_deref(), 1, 120);
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LinkRequest {
    /// Every transaction that paid the entry.
    transaction_ids: Option<Vec<i64>>,
    /// The same for a single one.
    transaction_id: Option<i64>,
}

impl LinkRequest {
    fn ids(&self) -> Vec<i64> {
        self.transaction_ids
            .clone()
            .unwrap_or_else(|| self.transaction_id.into_iter().collect())
    }
}

impl Validate for LinkRequest {
    fn validate(&self, errors: &mut Errors) {
        errors.not_null("transactionIds", self.ids().first());
    }
}

/// One request keeps a session open for all its entries: the app sends longer lists in parts.
const MAX_CORRECTIONS: usize = 100;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BulkCorrectionRequest {
    entry_ids: Option<Vec<i64>>,
    /// The widest gap the member agreed to correct, in euros.
    #[serde(default, with = "rust_decimal::serde::arbitrary_precision_option")]
    max_diff_eur: Option<Decimal>,
}

impl Validate for BulkCorrectionRequest {
    fn validate(&self, errors: &mut Errors) {
        errors.not_empty("entryIds", self.entry_ids.as_deref());
        if self
            .entry_ids
            .as_ref()
            .is_some_and(|ids| ids.len() > MAX_CORRECTIONS)
        {
            errors.add(
                "entryIds",
                format!("at most {MAX_CORRECTIONS} entries at a time"),
            );
        }
        if self.max_diff_eur.is_some_and(|max| max <= Decimal::ZERO) {
            errors.add("maxDiffEur", "must be greater than 0");
        }
    }
}

/// What a correction changed, in the currency of the entry.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CorrectionDto {
    entry_id: i64,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    old_amount: Decimal,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    new_amount: Decimal,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    old_self_share: Decimal,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    new_self_share: Decimal,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    old_other_share: Decimal,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    new_other_share: Decimal,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct FailedCorrectionDto {
    entry_id: i64,
    error: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BulkCorrectionResponse {
    succeeded: Vec<CorrectionDto>,
    failed: Vec<FailedCorrectionDto>,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionDto {
    id: i64,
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
#[derive(Debug, Clone, Serialize)]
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
    /// Set on a Swile charge shown with its cancellation: `amount` is then the net of the two.
    complement: Option<ComplementDto>,
    /// The other expenses this transaction pays.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    shared_with: Vec<SharedEntryDto>,
}

/// The two bank rows behind a Swile complement, both positive.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
struct ComplementDto {
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    charge_amount: Decimal,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    refund_amount: Decimal,
}

impl From<swile::Complement> for ComplementDto {
    fn from(pair: swile::Complement) -> Self {
        Self {
            charge_amount: pair.charge.normalize(),
            refund_amount: pair.refund.normalize(),
        }
    }
}

/// The amounts a linked line shows: its own, and the two rows of a complement.
fn shown_amounts(tx: &MatchedTransactionDto) -> impl Iterator<Item = Decimal> {
    let complement = tx.complement.map(|p| [p.charge_amount, p.refund_amount]);
    std::iter::once(tx.amount).chain(complement.into_iter().flatten())
}

/// Shows a linked charge and its cancellation as one line, at what they cost.
fn merge_complements(
    rows: Vec<&LinkedTxRow>,
    pairs: &[swile::Complement],
) -> Vec<MatchedTransactionDto> {
    let linked = |id: i64| rows.iter().any(|t| t.id == id);
    let pairs: Vec<&swile::Complement> = pairs
        .iter()
        .filter(|p| linked(p.charge_id) && linked(p.refund_id))
        .collect();
    rows.into_iter()
        .filter(|t| !pairs.iter().any(|p| p.refund_id == t.id))
        .map(|t| {
            let mut dto = to_matched_tx_dto(t);
            if let Some(pair) = pairs.iter().find(|p| p.charge_id == t.id) {
                dto.amount = (-pair.net()).normalize();
                dto.complement = Some((**pair).into());
            }
            dto
        })
        .collect()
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
    gaps: i64,
}

/// What a linked entry says was paid, against what its bank transactions say. In euros.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AmountGapDto {
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    bank_amount: Decimal,
    /// Tricount less bank.
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    amount: Decimal,
    /// What the gap adds to the couple balance: above zero in the member's favour.
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    balance_impact: Decimal,
    /// Set for a shared payment: what all its expenses add up to. The gap is that of the group,
    /// carried by its first expense.
    #[serde(with = "rust_decimal::serde::arbitrary_precision_option")]
    tricount_amount: Option<Decimal>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct GapTotalsDto {
    count: i64,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    amount: Decimal,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    balance_impact: Decimal,
}

impl GapTotalsDto {
    fn add(&mut self, gap: &AmountGapDto) {
        self.count += 1;
        self.amount += gap.amount;
        self.balance_impact += gap.balance_impact;
    }
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct GapSummaryDto {
    #[serde(flatten)]
    all: GapTotalsDto,
    /// Tricount above the bank: a transaction is missing, or the amount is mistyped.
    tricount_above_bank: GapTotalsDto,
    /// The bank above Tricount: only a part of the purchase is shared.
    bank_above_tricount: GapTotalsDto,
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
    /// Every transaction linked to the entry.
    matched_transactions: Vec<MatchedTransactionDto>,
    /// The first of them.
    matched_transaction: Option<MatchedTransactionDto>,
    /// The second one.
    split_transaction: Option<MatchedTransactionDto>,
    /// Present on a linked entry whose amount is not the one the bank shows.
    gap: Option<AmountGapDto>,
    /// The other expenses paid by the same payment.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    shared_with: Vec<SharedEntryDto>,
    candidates: Vec<ReviewCandidateDto>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct EntriesListResponse {
    counts: EntryCountsDto,
    gap_summary: GapSummaryDto,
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
    complement: Option<ComplementDto>,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    resulting_personal_share_percent: Decimal,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    resulting_personal_amount: Decimal,
    /// The expenses this transaction already pays: it can pay this one too.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    linked_to: Vec<SharedEntryDto>,
    /// In euros, what those expenses leave of the payment.
    #[serde(with = "rust_decimal::serde::arbitrary_precision_option")]
    remaining_amount: Option<Decimal>,
}

/// An expense paid by the same payment.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SharedEntryDto {
    entry_id: i64,
    description: String,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    total_amount: Decimal,
    currency: String,
}

/// The other entries of the group, in the order of their date.
fn shared_entries(
    group: &shared::Group,
    terms: &HashMap<i64, shared::Terms>,
    entry_id: i64,
) -> Vec<SharedEntryDto> {
    let mut others: Vec<&shared::Terms> = group
        .entry_ids
        .iter()
        .filter(|id| **id != entry_id)
        .filter_map(|id| terms.get(id))
        .collect();
    others.sort_by_key(|t| (t.entry_date, t.id));
    others
        .into_iter()
        .map(|t| SharedEntryDto {
            entry_id: t.id,
            description: t.description.clone(),
            total_amount: t.total_amount.normalize(),
            currency: t.currency.clone(),
        })
        .collect()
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

/// An expense of a Tricount at 100%, and the bank transactions that paid it.
pub struct SharedExpense {
    pub date: NaiveDate,
    /// In euros.
    pub amount: Decimal,
    pub category_id: Option<i64>,
    pub transaction_ids: Vec<i64>,
}

#[derive(DbFromRow)]
struct SharedExpenseRow {
    id: i64,
    entry_date: NaiveDate,
    total_amount: Decimal,
    currency: String,
}

#[derive(DbFromRow)]
struct LinkRow {
    entry_id: i64,
    transaction_id: i64,
    category_id: Option<i64>,
}

/// Every link of the member's Tricounts, those of an entry in order.
async fn link_rows(db: impl DbExec<'_>, member_id: i64) -> sqlx::Result<Vec<LinkRow>> {
    db::query_as(
        "SELECT l.entry_id, l.transaction_id, \
         CASE WHEN cat.kind = 'TRANSFER'::category_kind THEN NULL ELSE t.category_id END AS category_id \
         FROM tricount_entry_transaction l \
         JOIN tricount_entry e ON e.id = l.entry_id \
         JOIN tricount_connection c ON c.id = e.connection_id \
         JOIN \"transaction\" t ON t.id = l.transaction_id \
         LEFT JOIN category cat ON cat.id = t.category_id \
         WHERE c.member_id = $1 \
         ORDER BY l.entry_id, CASE WHEN l.transaction_id = e.matched_transaction_id THEN 0 \
         WHEN l.transaction_id = e.split_transaction_id THEN 1 ELSE 2 END, \
         l.created_at, l.transaction_id",
    )
    .bind(member_id)
    .fetch_all(db)
    .await
}

/// The transactions behind each entry of the member. An entry without any is absent.
async fn links_of_member(
    db: impl DbExec<'_>,
    member_id: i64,
) -> sqlx::Result<HashMap<i64, Vec<i64>>> {
    let mut links: HashMap<i64, Vec<i64>> = HashMap::new();
    for row in link_rows(db, member_id).await? {
        links
            .entry(row.entry_id)
            .or_default()
            .push(row.transaction_id);
    }
    Ok(links)
}

/// The (entry, transaction) pairs the member refused.
async fn rejections_of_member(
    db: impl DbExec<'_>,
    member_id: i64,
) -> sqlx::Result<HashSet<(i64, i64)>> {
    let rows: Vec<(i64, i64)> = db::query_as(
        "SELECT r.entry_id, r.transaction_id FROM tricount_entry_rejection r \
         JOIN tricount_entry e ON e.id = r.entry_id \
         JOIN tricount_connection c ON c.id = e.connection_id WHERE c.member_id = $1",
    )
    .bind(member_id)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().collect())
}

/// Makes `tx_ids` the transactions of an entry. The two columns of the entry mirror the first two.
async fn set_links<'e>(
    tx: &mut crate::db::DbTx<'e>,
    entry_id: i64,
    tx_ids: &[i64],
    now: DateTime<Utc>,
) -> sqlx::Result<()> {
    db::query(
        "DELETE FROM tricount_entry_transaction \
         WHERE entry_id = $1 AND NOT (transaction_id = ANY($2))",
    )
    .bind(entry_id)
    .bind(tx_ids)
    .execute(&mut *tx)
    .await?;
    for tx_id in tx_ids {
        db::query(
            "INSERT INTO tricount_entry_transaction (entry_id, transaction_id, created_at) \
             VALUES ($1, $2, $3) ON CONFLICT (entry_id, transaction_id) DO NOTHING",
        )
        .bind(entry_id)
        .bind(*tx_id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    db::query(
        "UPDATE tricount_entry SET matched_transaction_id = $2, split_transaction_id = $3 \
         WHERE id = $1",
    )
    .bind(entry_id)
    .bind(tx_ids.first().copied())
    .bind(tx_ids.get(1).copied())
    .execute(&mut *tx)
    .await?;
    swile::take_purchase_category(tx, tx_ids).await?;
    Ok(())
}

async fn load_legs(db: impl DbExec<'_>, tx_ids: &[i64]) -> sqlx::Result<Vec<Leg>> {
    db::query_as(
        "SELECT id, amount, native_currency, personal_share_percent, personal_share_manual \
         FROM \"transaction\" WHERE id = ANY($1)",
    )
    .bind(tx_ids)
    .fetch_all(db)
    .await
}

/// A debit counted against the credits: the legs of an entry go one way, except the cancellation
/// of a Swile charge.
async fn signed_eur(
    prices: &dyn PriceRead,
    today: NaiveDate,
    amount: Decimal,
    currency: &str,
) -> Decimal {
    let eur = to_eur(prices, today, amount.abs(), currency).await;
    if amount.is_sign_negative() { -eur } else { eur }
}

/// The member's part of each transaction of an entry: the same one for all, over their sum.
async fn share_of_legs(
    prices: &dyn PriceRead,
    today: NaiveDate,
    legs: &[Leg],
    other_share_eur: Decimal,
) -> Decimal {
    let mut net = Decimal::ZERO;
    for leg in legs {
        net += signed_eur(prices, today, leg.amount, &leg.native_currency).await;
    }
    compute_personal_share_percent(net.abs(), other_share_eur)
}

impl Leg {
    /// Whether the member typed the share themselves. Before mid-December 2026 a link by hand
    /// flagged its own share as typed: such a flag on `link_share`, the share that link computes,
    /// is not the member's.
    fn is_typed(&self, link_share: Option<Decimal>) -> bool {
        self.personal_share_manual
            && (link_share.is_none() || self.personal_share_percent != link_share)
    }
}

/// Makes transactions count in full again, unless the member typed their share.
async fn release_legs<'e>(
    tx: &mut crate::db::DbTx<'e>,
    legs: impl Iterator<Item = &Leg>,
    link_share: Option<Decimal>,
) -> sqlx::Result<()> {
    let ids: Vec<i64> = legs
        .filter(|leg| !leg.is_typed(link_share))
        .map(|leg| leg.id)
        .collect();
    db::query(
        "UPDATE \"transaction\" SET personal_share_percent = NULL, personal_share_manual = false \
         WHERE id = ANY($1)",
    )
    .bind(&ids)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// What the member's Tricounts spent, whoever paid: no reimbursement, income or ignored entry.
/// The category is the one of the first linked transaction that has one, the co-payer's included.
pub async fn shared_expenses(state: &AppState, member_id: i64) -> AppResult<Vec<SharedExpense>> {
    let rows: Vec<SharedExpenseRow> = db::query_as(
        "SELECT e.id, e.entry_date, e.total_amount, e.currency \
         FROM tricount_entry e JOIN tricount_connection c ON c.id = e.connection_id \
         WHERE c.member_id = $1 AND e.entry_type = 'NORMAL' \
         AND e.match_status NOT IN ('SETTLEMENT', 'IGNORED')",
    )
    .bind(member_id)
    .fetch_all(&state.db)
    .await?;
    let mut links: HashMap<i64, Vec<LinkRow>> = HashMap::new();
    for link in link_rows(&state.db, member_id).await? {
        links.entry(link.entry_id).or_default().push(link);
    }
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let linked = links.remove(&row.id).unwrap_or_default();
        out.push(SharedExpense {
            date: row.entry_date,
            amount: to_eur(
                &*state.ledger.prices,
                state.clock.today(),
                row.total_amount,
                &row.currency,
            )
            .await,
            category_id: linked.iter().find_map(|l| l.category_id),
            transaction_ids: linked.iter().map(|l| l.transaction_id).collect(),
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
    let key = extract_public_key(req.url_or_key.as_deref().unwrap_or_default())?;
    let reg = fetch_registry(tricount_base_url(&state), &key).await?;
    let summary = connect(
        &state,
        auth.member_id,
        &reg,
        req.self_alias.as_deref().unwrap_or_default().trim(),
        req.auto_neutralize_settlements.unwrap_or(true),
    )
    .await?;
    Ok((StatusCode::CREATED, axum::Json(summary)))
}

/// The Tricounts connected by the members who share an account with this one, oldest first.
async fn household_connections(state: &AppState, member_id: i64) -> AppResult<Vec<ConnectionRow>> {
    let mut conn = state.db.pool_handle();
    let others = access::co_holders(&mut conn, member_id, false).await?;
    Ok(db::query_as(
        "SELECT id, member_id, public_key, title, currency, self_alias, budget_account_id, \
         auto_neutralize_settlements, last_synced_at \
         FROM tricount_connection WHERE member_id = ANY($1) ORDER BY id",
    )
    .bind(&others)
    .fetch_all(&mut conn)
    .await?)
}

/// The participants of a Tricount the household has not claimed, as the Tricount spells them.
fn unclaimed(reg: &ParsedRegistry, household: &[ConnectionRow], public_key: &str) -> Vec<String> {
    let claimed: HashSet<String> = household
        .iter()
        .filter(|row| row.public_key == public_key)
        .map(|row| client::normalize_alias(&row.self_alias))
        .collect();
    reg.members
        .iter()
        .filter(|name| !claimed.contains(&client::normalize_alias(name)))
        .cloned()
        .collect()
}

async fn household_available(
    State(state): State<AppState>,
    auth: Auth,
) -> AppResult<axum::Json<Vec<HouseholdTricountDto>>> {
    let household = household_connections(&state, auth.member_id).await?;
    let mut seen: HashSet<String> = db::query_scalar::<String>(
        "SELECT public_key FROM tricount_connection WHERE member_id = $1",
    )
    .bind(auth.member_id)
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .collect();
    let mut out = Vec::new();
    for row in &household {
        if !seen.insert(row.public_key.clone()) {
            continue;
        }
        let reg = match fetch_registry(tricount_base_url(&state), &row.public_key).await {
            Ok(reg) => reg,
            Err(_) => {
                tracing::warn!("Household Tricount {} could not be read, left out", row.id);
                continue;
            }
        };
        out.push(HouseholdTricountDto {
            source_connection_id: row.id,
            title: row.title.clone(),
            currency: row.currency.clone(),
            participants: unclaimed(&reg, &household, &row.public_key),
        });
    }
    Ok(axum::Json(out))
}

async fn join_household(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<JoinHouseholdRequest>,
) -> AppResult<(StatusCode, axum::Json<SyncSummaryDto>)> {
    let household = household_connections(&state, auth.member_id).await?;
    // The same answer whether the Tricount is a stranger's or does not exist.
    let source = household
        .iter()
        .find(|row| Some(row.id) == req.source_connection_id)
        .ok_or_else(|| AppError::NotFound("Tricount connection not found".to_owned()))?;
    let reg = fetch_registry(tricount_base_url(&state), &source.public_key).await?;
    let wanted = client::normalize_alias(req.self_alias.as_deref().unwrap_or_default());
    let self_alias = unclaimed(&reg, &household, &source.public_key)
        .into_iter()
        .find(|name| client::normalize_alias(name) == wanted)
        .ok_or_else(|| {
            AppError::BadRequest("This participant is not available in the Tricount".to_owned())
        })?;
    let summary = connect(&state, auth.member_id, &reg, &self_alias, true).await?;
    Ok((StatusCode::CREATED, axum::Json(summary)))
}

/// Stores the member's connection to a Tricount with its budget-only account, then syncs it. The
/// registry comes in already read: no request goes out while a transaction is open.
async fn connect(
    state: &AppState,
    member_id: i64,
    reg: &ParsedRegistry,
    self_alias: &str,
    auto_neutralize: bool,
) -> AppResult<SyncSummaryDto> {
    prefetch_registry_currencies(state, reg).await;

    let now = state.clock.now();
    let mut tx = state.db.begin().await?;

    // Check uniqueness per member cleanly before inserting.
    let exists: bool = db::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM tricount_connection WHERE member_id = $1 AND public_key = $2)",
    )
    .bind(member_id)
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
        member_id,
        format!("Tricount — {}", reg.title),
        AccountType::Checking,
    );
    acct_draft.provider = Some(TRICOUNT_PROVIDER.to_owned());
    acct_draft.currency = "EUR".to_owned();
    acct_draft.is_manual = false;
    acct_draft.color = TRICOUNT_ACCOUNT_COLOR.to_owned();
    acct_draft.exclude_from_net_worth = true;
    let budget_account = accounts::insert(&mut tx, &acct_draft, now).await?;

    let conn_row: ConnectionRow = db::query_as(
        "INSERT INTO tricount_connection \
         (member_id, public_key, title, currency, self_alias, budget_account_id, auto_neutralize_settlements, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $8) \
         RETURNING id, member_id, public_key, title, currency, self_alias, budget_account_id, \
         auto_neutralize_settlements, last_synced_at",
    )
    .bind(member_id)
    .bind(&reg.public_key)
    .bind(&reg.title)
    .bind(&reg.currency)
    .bind(self_alias)
    .bind(budget_account.id)
    .bind(auto_neutralize)
    .bind(now)
    .fetch_one(&mut tx)
    .await?;

    tx.commit().await?;

    apply_registry_sync(state, &conn_row, reg).await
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

/// Loads eligible unlinked personal bank transactions for matching, debits and credits alike:
/// [`candidates_for`] keeps those an entry can be.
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

    let (wallet, credited) = cash::converted(conn, member_id).await?;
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
        // Another Tricount's budget account holds what co-payers paid: no voucher there. The cash
        // wallet is left out of the net worth without being one either.
        if acct.exclude_from_net_worth && !cash::is_wallet(&acct) {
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

    let pairs = swile::pairs_of_accounts(&mut *conn, &eligible_account_ids).await?;
    let others = shared::linked_by_others(&mut *conn, member_id).await?;

    let mut out = Vec::new();
    for tx in txs {
        if tx.amount.is_zero() {
            continue;
        }
        if already_linked_tx_ids.contains(&tx.id)
            || others.contains(&tx.id)
            || credited.contains(&tx.id)
        {
            continue;
        }
        // The wallet's computed rows are no payment: only what the member typed there is.
        if Some(tx.account_id) == wallet && !tx.is_manual {
            continue;
        }
        // A pair is one candidate, under its charge, for what it really cost.
        let complement = pairs.iter().find(|p| p.holds(tx.id)).copied();
        if complement.is_some_and(|p| {
            p.refund_id == tx.id
                || p.net().is_zero()
                || already_linked_tx_ids.contains(&p.refund_id)
        }) {
            continue;
        }
        let raw_amount = complement.map_or(tx.amount, |p| -p.net());
        let eur = to_eur(prices, today, raw_amount.abs(), &tx.native_currency).await;
        let account_name = account_names
            .get(&tx.account_id)
            .cloned()
            .unwrap_or_default();
        let category = tx.category_id.and_then(|id| categories.get(&id));
        let split_leg = split_legs
            .get(&tx.account_id)
            .copied()
            .filter(|_| complement.is_none())
            .filter(|_| category.is_none_or(|c| c.kind != CategoryKind::Transfer));
        out.push(BankCandidate {
            tx_id: tx.id,
            account_id: tx.account_id,
            account_name,
            date: tx.date,
            abs_amount_eur: eur,
            raw_amount,
            complement,
            native_currency: tx.native_currency,
            description: tx.description,
            merchant_label: tx.merchant_label,
            counterparty: tx.counterparty,
            category_slug: category.and_then(|c| c.slug.clone()),
            personal_share_manual: tx.personal_share_manual,
            is_transfer: category.is_some_and(|c| c.kind == CategoryKind::Transfer),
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
        .filter(|a| Some(a.id) != exclude_account_id && !cash::is_wallet(a))
        .map(|a| a.id)
        .collect();
    if acct_ids.is_empty() {
        return Ok(Vec::new());
    }

    let rows: Vec<SettlementTxRow> = db::query_as(
        "SELECT id, date, amount, native_currency, description, merchant_label, counterparty, \
         budget_neutral \
         FROM \"transaction\" \
         WHERE account_id = ANY($1) \
         ORDER BY date DESC, id DESC",
    )
    .bind(&acct_ids)
    .fetch_all(&mut *conn)
    .await?;

    let others = shared::linked_by_others(&mut *conn, member_id).await?;
    let mut pool = Vec::with_capacity(rows.len());
    for row in rows {
        if row.amount.is_zero()
            || already_linked_tx_ids.contains(&row.id)
            || others.contains(&row.id)
        {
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
            budget_neutral: row.budget_neutral,
        });
    }
    Ok(pool)
}

/// Neutralizes a settlement bank transaction so it counts for `0 EUR` in Budget / Cashflow in both
/// directions: its personal share becomes 0 and, unless it already has a `TRANSFER` category or one
/// the member chose, it gets the member's transfer category. A share the member typed locks the
/// transaction. Returns whether anything changed.
async fn neutralize_settlement_tx<'e>(
    tx: &mut crate::db::DbTx<'e>,
    tx_id: i64,
    transfer_category_ids: &HashSet<i64>,
    default_transfer_category_id: Option<i64>,
) -> sqlx::Result<bool> {
    let (category_id, category_manual, share, share_manual): (
        Option<i64>,
        bool,
        Option<Decimal>,
        bool,
    ) = db::query_as(
        "SELECT category_id, category_manual, personal_share_percent, personal_share_manual \
         FROM \"transaction\" WHERE id = $1",
    )
    .bind(tx_id)
    .fetch_one(&mut *tx)
    .await?;
    if share_manual {
        return Ok(false);
    }
    let keeps_category =
        category_manual || category_id.is_some_and(|id| transfer_category_ids.contains(&id));
    if let Some(transfer_id) = default_transfer_category_id.filter(|_| !keeps_category) {
        db::query(
            "UPDATE \"transaction\" \
             SET personal_share_percent = $2, category_id = $3, \
                 ai_suggested_category_id = NULL, ai_confidence = NULL \
             WHERE id = $1",
        )
        .bind(tx_id)
        .bind(Decimal::ZERO)
        .bind(transfer_id)
        .execute(&mut *tx)
        .await?;
        return Ok(true);
    }
    if share == Some(Decimal::ZERO) {
        return Ok(false);
    }
    set_personal_share(&mut *tx, tx_id, Decimal::ZERO).await?;
    Ok(true)
}

/// A registry entry seen by the member, with its amounts in EUR too.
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

/// What an entry does to the transactions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// Neutralizes a transfer between the members.
    Settlement,
    /// Adds the member's part to the budget account.
    CoPayer,
    /// Sets the member's part of their own bank transaction.
    SelfPaid,
    /// Nothing: the entry does not concern the member, or only them.
    None,
}

impl Role {
    fn of_status(match_status: &str) -> Self {
        match match_status {
            "SETTLEMENT" => Self::Settlement,
            "IMPORTED_CO_PAYER" => Self::CoPayer,
            "MATCHED_EXACT" | "MATCHED_FUZZY" | "MATCHED_MANUAL" => Self::SelfPaid,
            _ => Self::None,
        }
    }
}

impl PreparedEntry {
    fn role(&self) -> Role {
        if self.entry_type == "BALANCE" {
            Role::Settlement
        } else if !self.paid_by_self && self.self_share_eur > Decimal::ZERO {
            Role::CoPayer
        } else if self.paid_by_self && self.other_share_eur > Decimal::ZERO {
            Role::SelfPaid
        } else {
            Role::None
        }
    }
}

/// An expense is a debit of the bank account, an income received for the group a credit.
fn moves_like(entry_type: &str, amount: Decimal) -> bool {
    amount.is_sign_positive() == entry_type.eq_ignore_ascii_case("INCOME")
}

/// The transactions that can be this entry.
fn candidates_for(entry_type: &str, candidates: &[BankCandidate]) -> Vec<BankCandidate> {
    candidates
        .iter()
        .filter(|c| moves_like(entry_type, c.raw_amount))
        .cloned()
        .collect()
}

/// What the list suggests for an entry to review. A refused transaction can only be searched for.
fn suggestions_for(
    entry: &EntryRow,
    candidates: &[BankCandidate],
    rejected: &HashSet<(i64, i64)>,
) -> Vec<BankCandidate> {
    let mut out = candidates_for(&entry.entry_type, candidates);
    out.retain(|c| !rejected.contains(&(entry.id, c.tx_id)));
    out
}

/// What the sync may link to this entry by itself: free, going the right way, not refused before,
/// and for an expense a purchase.
fn automatic_candidates(
    entry: &PreparedEntry,
    entry_id: Option<i64>,
    candidates: &[BankCandidate],
    claimed: &HashSet<i64>,
    rejected: &HashSet<(i64, i64)>,
) -> Vec<BankCandidate> {
    let is_income = entry.entry_type.eq_ignore_ascii_case("INCOME");
    candidates
        .iter()
        .filter(|c| moves_like(&entry.entry_type, c.raw_amount))
        .filter(|c| !claimed.contains(&c.tx_id))
        .filter(|c| entry_id.is_none_or(|id| !rejected.contains(&(id, c.tx_id))))
        .filter(|c| is_income || is_purchase(c) || c.complement.is_some())
        .cloned()
        .collect()
}

/// `covered_eur` is what the transactions already chosen for the entry add up to.
fn review_candidate(
    c: &BankCandidate,
    score: i32,
    other_share_eur: Decimal,
    covered_eur: Decimal,
) -> ReviewCandidateDto {
    let pct = compute_personal_share_percent(covered_eur + c.abs_amount_eur, other_share_eur);
    let personal = set_scale((c.abs_amount_eur * pct) / Decimal::ONE_HUNDRED, 2, HALF_UP);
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
        complement: c.complement.map(ComplementDto::from),
        resulting_personal_share_percent: pct,
        resulting_personal_amount: if c.raw_amount.is_sign_negative() {
            -personal
        } else {
            personal
        },
        linked_to: Vec::new(),
        remaining_amount: None,
    }
}

/// Undoes what an entry did to its transactions: the co-payer's copy goes, and the member's own
/// count in full again, unless they typed the share themselves.
async fn release_transactions<'e>(
    tx: &mut crate::db::DbTx<'e>,
    entry: &EntryRow,
    linked: &[i64],
    prices: &dyn PriceRead,
    today: NaiveDate,
) -> sqlx::Result<()> {
    if entry.match_status == "IMPORTED_CO_PAYER" {
        for tx_id in linked {
            transactions::delete(&mut *tx, *tx_id).await?;
        }
        return Ok(());
    }
    swile::give_category_back(tx, linked).await?;
    let legs = load_legs(&mut *tx, linked).await?;
    let link_share = if entry.match_status == "MATCHED_MANUAL" {
        let other_eur = to_eur(prices, today, entry.other_share, &entry.currency).await;
        Some(share_of_legs(prices, today, &legs, other_eur).await)
    } else {
        None
    };
    release_legs(tx, legs.iter(), link_share).await
}

/// Deletes transactions of the member that turned out never to have happened and frees the entries
/// they paid. A link made by hand keeps its other transactions, as [`relink`] does; an automatic one
/// no longer holds, so all of them are freed, none refused. All or nothing.
pub async fn delete_void_transactions(
    state: &AppState,
    member_id: i64,
    void: &[i64],
) -> AppResult<()> {
    let today = state.clock.today();
    let now = state.clock.now();
    let prices = &*state.ledger.prices;

    // The rates are read before the write transaction (SQLite one-writer rule).
    cash::prefetch(state, member_id).await?;
    let mut conn = state.db.pool_handle();
    let links = links_of_member(&mut conn, member_id).await?;
    let terms = shared::terms_of_member(&mut conn, member_id).await?;
    let mut after = links.clone();
    let mut affected = HashSet::new();
    let mut prior = HashMap::new();
    let mut freed = Vec::new();
    for group in shared::groups(&links) {
        if !group.tx_ids.iter().any(|id| void.contains(id)) {
            continue;
        }
        affected.extend(group.tx_ids.iter().copied());
        let manual = |id: &i64| {
            terms
                .get(id)
                .is_some_and(|t| t.match_status == "MATCHED_MANUAL")
        };
        if group.entry_ids.iter().any(manual) {
            let (_, share) =
                shared::share_of_group(&mut conn, prices, today, &terms, &group).await?;
            prior.extend(group.tx_ids.iter().map(|id| (*id, share)));
        }
        for entry_id in group.entry_ids {
            let Some(left) = after.get_mut(&entry_id) else {
                continue;
            };
            if !left.iter().any(|id| void.contains(id)) {
                continue;
            }
            let status = terms.get(&entry_id).map_or("", |t| t.match_status.as_str());
            if matches!(status, "MATCHED_EXACT" | "MATCHED_FUZZY") {
                left.clear();
            } else {
                left.retain(|id| !void.contains(id));
            }
            freed.push((entry_id, left.clone(), Role::of_status(status)));
        }
    }
    // What no entry holds any more counts in full again.
    let held: HashSet<i64> = after.values().flatten().copied().collect();
    let released: Vec<i64> = affected
        .iter()
        .copied()
        .filter(|id| !held.contains(id) && !void.contains(id))
        .collect();
    let released = load_legs(&mut conn, &released).await?;

    let mut tx = state.db.begin().await?;
    let touched: Vec<i64> = affected.iter().copied().collect();
    swile::give_category_back(&mut tx, &touched).await?;
    for leg in &released {
        release_legs(&mut tx, std::iter::once(leg), prior.get(&leg.id).copied()).await?;
    }
    for (entry_id, left, role) in freed {
        if role == Role::SelfPaid {
            let (status, score) = if left.is_empty() {
                ("NEEDS_REVIEW", None)
            } else {
                ("MATCHED_MANUAL", Some(100))
            };
            db::query(
                "UPDATE tricount_entry SET match_status = $2, match_score = $3, updated_at = $4 \
                 WHERE id = $1",
            )
            .bind(entry_id)
            .bind(status)
            .bind(score)
            .bind(now)
            .execute(&mut tx)
            .await?;
        }
        set_links(&mut tx, entry_id, &left, now).await?;
    }
    for id in void {
        transactions::delete(&mut tx, *id).await?;
    }
    shared::reweigh(&mut tx, prices, today, member_id, &prior, |g| {
        g.tx_ids.iter().any(|id| affected.contains(id))
    })
    .await?;
    tx.commit().await?;
    Ok(())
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
    let mut links = links_of_member(&mut read_conn, conn_row.member_id).await?;
    let linked_tx_ids: HashSet<i64> = links.values().flatten().copied().collect();
    let rejected = rejections_of_member(&mut read_conn, conn_row.member_id).await?;

    let mut candidates = load_eligible_candidates(
        &mut read_conn,
        prices,
        today,
        conn_row.member_id,
        conn_row.budget_account_id,
        &linked_tx_ids,
    )
    .await?;
    // Nothing is linked to the cash wallet by itself.
    let (wallet, _) = cash::converted(&mut read_conn, conn_row.member_id).await?;
    candidates.retain(|c| Some(c.account_id) != wallet);
    // An outflow left by a connection since removed: its entry takes it back.
    let cash_outflows: HashMap<String, i64> = match wallet {
        Some(wallet) => db::query_as::<(String, i64)>(
            "SELECT external_id, id FROM \"transaction\" \
             WHERE account_id = $1 AND external_id LIKE 'tri:%'",
        )
        .bind(wallet)
        .fetch_all(&mut read_conn)
        .await?
        .into_iter()
        .collect(),
        None => HashMap::new(),
    };

    // Load unlinked candidate bank transfers for settlement neutralization (both inflows and outflows).
    let mut settlement_candidates: Vec<SettlementCandidate> =
        if conn_row.auto_neutralize_settlements {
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

    cash::prefetch(state, conn_row.member_id).await?;

    // Open write transaction to apply all updates atomically.
    let mut tx = state.db.begin().await?;
    // A link made while this sync was reading must not be shared by it.
    members::lock(&mut tx, conn_row.member_id).await?;
    let taken_since: HashSet<i64> = links_of_member(&mut tx, conn_row.member_id)
        .await?
        .into_values()
        .flatten()
        .collect();
    candidates.retain(|c| !taken_since.contains(&c.tx_id));
    settlement_candidates.retain(|c| !taken_since.contains(&c.tx_id));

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

    let mut existing_entries: HashMap<String, EntryRow> = db::query_as::<EntryRow>(
        "SELECT id, external_uuid, entry_date, entry_type, description, \
         payer_name, total_amount, currency, self_share, other_share, match_status, match_score \
         FROM tricount_entry WHERE connection_id = $1",
    )
    .bind(conn_row.id)
    .fetch_all(&mut tx)
    .await?
    .into_iter()
    .map(|e| (e.external_uuid.clone(), e))
    .collect();

    // Undo what an entry did once it left the Tricount, or once an edit gave it another role. Its
    // transactions are candidates again from the next sync. No entry at all is an unusable answer
    // rather than a Tricount emptied on purpose: nothing is undone then.
    let mut released: HashSet<i64> = HashSet::new();
    if !prepared.is_empty() {
        let roles: HashMap<&str, Role> = prepared
            .iter()
            .map(|e| (e.external_uuid.as_str(), e.role()))
            .collect();
        let mut gone = Vec::new();
        for (uuid, prev) in &mut existing_entries {
            let role = roles.get(uuid.as_str()).copied();
            let old_role = Role::of_status(&prev.match_status);
            if role.is_some_and(|role| old_role == Role::None || old_role == role) {
                continue;
            }
            let linked = links.remove(&prev.id).unwrap_or_default();
            release_transactions(&mut tx, prev, &linked, prices, today).await?;
            released.extend(linked);
            if role.is_none() {
                gone.push(prev.id);
                continue;
            }
            prev.match_status = "NEEDS_REVIEW".to_owned();
        }
        db::query("DELETE FROM tricount_entry WHERE id = ANY($1)")
            .bind(&gone)
            .execute(&mut tx)
            .await?;
        existing_entries.retain(|_, e| !gone.contains(&e.id));
    }

    let links_of = |entry: &PreparedEntry| -> &[i64] {
        existing_entries
            .get(&entry.external_uuid)
            .and_then(|e| links.get(&e.id))
            .map_or(&[], Vec::as_slice)
    };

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
            if !links_of(entry).is_empty() {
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
        let linked = links_of(entry);

        // 1. Settlement / BALANCE entry
        if entry.entry_type == "BALANCE" {
            // A link is kept across syncs; the foreign key removes it when the transaction goes.
            let (tx_id, score) = match existing {
                Some(prev) if !linked.is_empty() => (linked.first().copied(), prev.match_score),
                _ => prematched_settlements
                    .remove(&idx)
                    .map_or((None, None), |best| (Some(best.tx_id), Some(best.score))),
            };
            if let Some(tx_id) = tx_id.filter(|_| conn_row.auto_neutralize_settlements)
                && neutralize_settlement_tx(
                    &mut tx,
                    tx_id,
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
                entry,
                "SETTLEMENT",
                tx_id.as_slice(),
                score,
                now,
            )
            .await?;
            continue;
        }

        // 2. Nothing for the member to share
        let role = entry.role();
        if role == Role::None {
            upsert_entry(&mut tx, conn_row.id, entry, "IGNORED", &[], None, now).await?;
            continue;
        }

        // 3. Paid, or received, by someone else: the member's part goes to the budget account
        if role == Role::CoPayer {
            let ext_id = format!("tricount:{}:{}", conn_row.id, entry.external_uuid);
            let tx_desc = if entry.payer_name.is_empty() {
                format!("{} (Tricount)", entry.description)
            } else {
                format!("{} (Tricount — {})", entry.description, entry.payer_name)
            };
            let part = set_scale(entry.self_share_eur, 2, HALF_UP);
            let amount = if entry.entry_type == "INCOME" {
                part
            } else {
                -part
            };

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
                    existing_tx.amount = amount;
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
                    let mut new_tx =
                        NewTransaction::new(budget_account_id, entry.entry_date, &tx_desc, amount);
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
                entry,
                "IMPORTED_CO_PAYER",
                &[tx_id],
                None,
                now,
            )
            .await?;
            co_payer_imported += 1;
            continue;
        }

        // 4. Paid by the member.
        // The links left are kept, and the share computed again unless the member typed it.
        if let Some(prev) = existing
            && Role::of_status(&prev.match_status) == Role::SelfPaid
            && !linked.is_empty()
        {
            let legs = load_legs(&mut tx, linked).await?;
            let pct = share_of_legs(prices, today, &legs, entry.other_share_eur).await;
            for leg in legs.iter().filter(|leg| !leg.personal_share_manual) {
                set_personal_share(&mut tx, leg.id, pct).await?;
            }
            upsert_entry(
                &mut tx,
                conn_row.id,
                entry,
                &prev.match_status,
                linked,
                prev.match_score,
                now,
            )
            .await?;
            match prev.match_status.as_str() {
                "MATCHED_EXACT" => matched_exact += 1,
                "MATCHED_FUZZY" => matched_fuzzy += 1,
                _ => {}
            }
            continue;
        }

        let key = format!("tri:{}:{}", conn_row.public_key, entry.external_uuid);
        if let Some(&outflow) = cash_outflows.get(&key)
            && linked.is_empty()
            && existing.is_none_or(|prev| prev.match_status != "IGNORED")
        {
            upsert_entry(
                &mut tx,
                conn_row.id,
                entry,
                "MATCHED_MANUAL",
                &[outflow],
                Some(100),
                now,
            )
            .await?;
            continue;
        }

        // Preserve IGNORED, and a manual link whose transaction is gone, across re-syncs.
        if let Some(prev) = existing
            && (prev.match_status == "MATCHED_MANUAL" || prev.match_status == "IGNORED")
        {
            upsert_entry(
                &mut tx,
                conn_row.id,
                entry,
                &prev.match_status,
                linked,
                prev.match_score,
                now,
            )
            .await?;
            continue;
        }

        // Run passes 1 to 3 against remaining unclaimed candidates.
        let entry_id = existing.map(|e| e.id);
        let available =
            automatic_candidates(entry, entry_id, &candidates, &claimed_tx_ids, &rejected);
        // A complement never pays an entry alone: it completes the voucher part.
        let singles: Vec<BankCandidate> = available
            .iter()
            .filter(|c| c.complement.is_none())
            .cloned()
            .collect();
        let mut outcome = match_entry(
            entry.entry_date,
            &entry.description,
            entry.total_eur,
            &singles,
        );
        // An exact voucher part and complement beats a close single amount, but waits for pass 4:
        // the voucher line may be the exact payment of another entry.
        // The close amount is kept in case pass 4 finds the voucher line taken.
        let mut close = None;
        if !matches!(outcome, MatchOutcome::MatchedExact { .. })
            && match_swile_complement(
                entry.entry_date,
                &entry.description,
                entry.total_eur,
                &available,
            )
            .is_some()
        {
            if let MatchOutcome::MatchedFuzzy { tx_id, score } = outcome {
                close = Some((tx_id, score));
            }
            outcome = MatchOutcome::NeedsReview;
        }

        let (status, tx_id, score) = match outcome {
            MatchOutcome::MatchedExact { tx_id, score } => {
                matched_exact += 1;
                ("MATCHED_EXACT", tx_id, score)
            }
            MatchOutcome::MatchedFuzzy { tx_id, score } => {
                matched_fuzzy += 1;
                ("MATCHED_FUZZY", tx_id, score)
            }
            MatchOutcome::NeedsReview => {
                upsert_entry(&mut tx, conn_row.id, entry, "NEEDS_REVIEW", &[], None, now).await?;
                unmatched.push((entry, entry_id, close));
                continue;
            }
        };
        claimed_tx_ids.insert(tx_id);
        if let Some(cand) = candidates.iter().find(|c| c.tx_id == tx_id)
            && !cand.personal_share_manual
        {
            let pct = compute_personal_share_percent(cand.abs_amount_eur, entry.other_share_eur);
            set_personal_share(&mut tx, tx_id, pct).await?;
        }
        upsert_entry(
            &mut tx,
            conn_row.id,
            entry,
            status,
            &[tx_id],
            Some(score),
            now,
        )
        .await?;
    }

    // Pass 4, once every entry had its chance at a single transaction: the pairs.
    let mut needs_review = 0usize;
    for (entry, entry_id, close) in unmatched {
        let available =
            automatic_candidates(entry, entry_id, &candidates, &claimed_tx_ids, &rejected);
        let complement = match_swile_complement(
            entry.entry_date,
            &entry.description,
            entry.total_eur,
            &available,
        );
        let Some(pair) = complement.or_else(|| {
            match_split_payment(
                entry.entry_date,
                &entry.description,
                entry.total_eur,
                &available,
            )
        }) else {
            if let Some((tx_id, score)) = close
                && let Some(cand) = available.iter().find(|c| c.tx_id == tx_id)
            {
                if !cand.personal_share_manual {
                    let pct =
                        compute_personal_share_percent(cand.abs_amount_eur, entry.other_share_eur);
                    set_personal_share(&mut tx, tx_id, pct).await?;
                }
                claimed_tx_ids.insert(tx_id);
                upsert_entry(
                    &mut tx,
                    conn_row.id,
                    entry,
                    "MATCHED_FUZZY",
                    &[tx_id],
                    Some(score),
                    now,
                )
                .await?;
                matched_fuzzy += 1;
            } else {
                needs_review += 1;
            }
            continue;
        };
        let legs: Vec<&BankCandidate> = available
            .iter()
            .filter(|c| pair.tx_ids.contains(&c.tx_id))
            .collect();
        let paid_eur: Decimal = legs.iter().map(|c| c.abs_amount_eur).sum();
        let pct = compute_personal_share_percent(paid_eur, entry.other_share_eur);
        for leg in legs.iter().filter(|c| !c.personal_share_manual) {
            set_personal_share(&mut tx, leg.tx_id, pct).await?;
        }
        // A complement is linked with its cancellation.
        let mut tx_ids = pair.tx_ids.to_vec();
        for refund_id in legs
            .iter()
            .filter_map(|c| c.complement)
            .map(|p| p.refund_id)
        {
            tx_ids.push(refund_id);
            // A share the member typed on the cancellation is kept too.
            db::query(
                "UPDATE \"transaction\" SET personal_share_percent = $2 \
                 WHERE id = $1 AND personal_share_manual = false",
            )
            .bind(refund_id)
            .bind(pct)
            .execute(&mut tx)
            .await?;
        }
        claimed_tx_ids.extend(tx_ids.iter().copied());
        upsert_entry(
            &mut tx,
            conn_row.id,
            entry,
            "MATCHED_FUZZY",
            &tx_ids,
            Some(pair.score),
            now,
        )
        .await?;
        matched_fuzzy += 1;
    }

    // A shared payment is weighed over all its expenses, this Tricount's or not. The sync itself
    // never shares one: the candidates leave out what is linked.
    shared::reweigh(
        &mut tx,
        prices,
        today,
        conn_row.member_id,
        &HashMap::new(),
        |g| g.entry_ids.len() > 1 || g.tx_ids.iter().any(|id| released.contains(id)),
    )
    .await?;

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
    cash::reconcile_logged(state, conn_row.member_id).await;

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

/// The same for a link made or corrected by hand: the share is the link's, not a typed one.
async fn set_link_share(db: impl DbExec<'_>, tx_id: i64, percent: Decimal) -> sqlx::Result<()> {
    db::query(
        "UPDATE \"transaction\" SET personal_share_percent = $2, personal_share_manual = false \
         WHERE id = $1",
    )
    .bind(tx_id)
    .bind(percent)
    .execute(db)
    .await?;
    Ok(())
}

async fn upsert_entry<'e>(
    tx: &mut crate::db::DbTx<'e>,
    connection_id: i64,
    entry: &PreparedEntry,
    match_status: &str,
    linked: &[i64],
    match_score: Option<i32>,
    now: DateTime<Utc>,
) -> sqlx::Result<()> {
    let entry_id: i64 = db::query_scalar(
        "INSERT INTO tricount_entry \
         (connection_id, external_uuid, entry_date, entry_type, description, payer_name, \
          total_amount, currency, self_share, other_share, match_status, \
          match_score, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $13) \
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
          match_score = EXCLUDED.match_score, \
          updated_at = EXCLUDED.updated_at RETURNING id",
    )
    .bind(connection_id)
    .bind(&entry.external_uuid)
    .bind(entry.entry_date)
    .bind(&entry.entry_type)
    .bind(&entry.description)
    .bind(&entry.payer_name)
    .bind(entry.total_amount)
    .bind(&entry.currency)
    .bind(entry.self_share)
    .bind(entry.other_share)
    .bind(match_status)
    .bind(match_score)
    .bind(now)
    .fetch_one(&mut *tx)
    .await?;
    set_links(tx, entry_id, linked, now).await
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
        "SELECT id, external_uuid, entry_date, entry_type, description, \
         payer_name, total_amount, currency, self_share, other_share, match_status, match_score \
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

    let links = links_of_member(&mut conn, auth.member_id).await?;
    let linked_tx_ids: HashSet<i64> = links.into_values().flatten().collect();
    let rejected = rejections_of_member(&mut conn, auth.member_id).await?;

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
            &suggestions_for(&entry, &candidates, &rejected),
            3,
        );
        let cand_dtos: Vec<ReviewCandidateDto> = ranked
            .into_iter()
            .filter_map(|scored| {
                let c = cand_by_id.get(&scored.tx_id)?;
                Some(review_candidate(c, scored.score, other_eur, Decimal::ZERO))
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

/// Under five cents, a gap is a rounding and not a typing mistake.
const GAP_THRESHOLD: Decimal = Decimal::from_parts(5, 0, 0, false, 2);

/// `bank_eur` is everything the bank shows for the entry, the sum of its transactions.
/// The co-payer's part of an expense is what they owe the member; of an income, what the member
/// owes them.
fn amount_gap(
    entry_type: &str,
    total_eur: Decimal,
    other_share_eur: Decimal,
    bank_eur: Decimal,
) -> Option<AmountGapDto> {
    let bank_eur = set_scale(bank_eur, 2, HALF_UP);
    let gap = set_scale(total_eur, 2, HALF_UP) - bank_eur;
    if gap.abs() < GAP_THRESHOLD || total_eur.is_zero() {
        return None;
    }
    let part = set_scale(gap * other_share_eur / total_eur, 2, HALF_UP);
    Some(AmountGapDto {
        tricount_amount: None,
        bank_amount: bank_eur,
        amount: gap,
        balance_impact: if entry_type.eq_ignore_ascii_case("INCOME") {
            -part
        } else {
            part
        },
    })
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
    let typed = params.string("q").unwrap_or_default();
    let search_q = Some(matching::normalize_text(&typed)).filter(|s| !s.is_empty());

    let conn_row = load_connection(&state.db, id, auth.member_id).await?;
    let today = state.clock.today();
    let prices = &*state.ledger.prices;
    let mut conn = state.db.pool_handle();

    let all_rows: Vec<EntryRow> = db::query_as(
        "SELECT id, external_uuid, entry_date, entry_type, description, \
         payer_name, total_amount, currency, self_share, other_share, match_status, match_score \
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
        gaps: 0,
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

    // Every linked transaction in one query: the gaps are counted whatever the filter.
    let links = links_of_member(&mut conn, auth.member_id).await?;
    let terms = shared::terms_of_member(&mut conn, auth.member_id).await?;
    let groups = shared::groups(&links);
    let group_of: HashMap<i64, &shared::Group> = groups
        .iter()
        .flat_map(|g| g.entry_ids.iter().map(move |id| (*id, g)))
        .collect();
    // A shared payment brings the transactions of the other expenses with it.
    let linked_ids: Vec<i64> = all_rows
        .iter()
        .filter_map(|r| group_of.get(&r.id))
        .flat_map(|g| g.tx_ids.iter().copied())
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

    let mut account_ids: Vec<i64> = linked_map.values().map(|t| t.account_id).collect();
    account_ids.sort_unstable();
    account_ids.dedup();
    let pairs = swile::pairs_of_accounts(&mut conn, &account_ids).await?;

    let linked_of = |entry_id: i64| {
        links
            .get(&entry_id)
            .into_iter()
            .flatten()
            .filter_map(|id| linked_map.get(id))
    };

    let mut gaps: HashMap<i64, AmountGapDto> = HashMap::new();
    let mut gap_summary = GapSummaryDto::default();
    for r in &all_rows {
        if Role::of_status(&r.match_status) != Role::SelfPaid || linked_of(r.id).next().is_none() {
            continue;
        }
        let Some(group) = group_of.get(&r.id) else {
            continue;
        };
        let members = || group.entry_ids.iter().filter_map(|id| terms.get(id));
        // One gap for a shared payment, on its first expense.
        let first = members().min_by_key(|t| (t.entry_date, t.id)).map(|t| t.id);
        if first != Some(r.id) {
            continue;
        }
        let mut bank_eur = Decimal::ZERO;
        for leg in group.tx_ids.iter().filter_map(|id| linked_map.get(id)) {
            bank_eur += signed_eur(prices, today, leg.amount, &leg.native_currency).await;
        }
        let bank_eur = bank_eur.abs();
        let mut total_eur = Decimal::ZERO;
        let mut other_eur = Decimal::ZERO;
        for t in members() {
            total_eur += to_eur(prices, today, t.total_amount, &t.currency).await;
            other_eur += to_eur(prices, today, t.other_share, &t.currency).await;
        }
        if let Some(mut gap) = amount_gap(&r.entry_type, total_eur, other_eur, bank_eur) {
            gap.tricount_amount =
                (group.entry_ids.len() > 1).then(|| set_scale(total_eur, 2, HALF_UP));
            counts.gaps += 1;
            gap_summary.all.add(&gap);
            if gap.amount > Decimal::ZERO {
                gap_summary.tricount_above_bank.add(&gap);
            } else {
                gap_summary.bank_above_tricount.add(&gap);
            }
            gaps.insert(r.id, gap);
        }
    }

    let status_rows: Vec<EntryRow> = all_rows
        .into_iter()
        .filter(|r| {
            if status_filter == "GAP" {
                gaps.contains_key(&r.id)
            } else {
                matches_status_filter(&r.match_status, &status_filter)
            }
        })
        .collect();

    // Load candidate bank transactions only if any returned row is NEEDS_REVIEW.
    let rejected = rejections_of_member(&mut conn, auth.member_id).await?;
    let has_pending = status_rows.iter().any(|r| r.match_status == "NEEDS_REVIEW");
    let candidates = if has_pending {
        let all_linked: HashSet<i64> = links.values().flatten().copied().collect();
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
        let mut linked = merge_complements(linked_of(entry.id).collect(), &pairs);
        for mt in &mut linked {
            let holders = shared::Group {
                entry_ids: links
                    .iter()
                    .filter(|(_, txs)| txs.contains(&mt.id))
                    .map(|(id, _)| *id)
                    .collect(),
                tx_ids: Vec::new(),
            };
            mt.shared_with = shared_entries(&holders, &terms, entry.id);
        }

        if let Some(q) = search_q.as_deref() {
            let mut haystack = format!("{} {}", entry.description, entry.payer_name);
            for mt in &linked {
                haystack.push(' ');
                haystack.push_str(&mt.description);
                haystack.push(' ');
                haystack.push_str(&mt.account_name);
                if let Some(ref m) = mt.merchant_label {
                    haystack.push(' ');
                    haystack.push_str(m);
                }
            }
            let by_amount = [entry.total_amount, entry.self_share]
                .into_iter()
                .chain(linked.iter().flat_map(shown_amounts))
                .any(|amount| amount_matches(&typed, amount));
            if !by_amount && !matching::normalize_text(&haystack).contains(q) {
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
                &suggestions_for(&entry, &candidates, &rejected),
                3,
            )
            .into_iter()
            .filter_map(|scored| {
                let c = cand_by_id.get(&scored.tx_id)?;
                Some(review_candidate(c, scored.score, other_eur, Decimal::ZERO))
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
            matched_transaction: linked.first().cloned(),
            split_transaction: linked.get(1).cloned(),
            matched_transactions: linked,
            gap: gaps.remove(&entry.id),
            shared_with: group_of
                .get(&entry.id)
                .map(|g| shared_entries(g, &terms, entry.id))
                .unwrap_or_default(),
            candidates: entry_cands,
        });
    }

    Ok(axum::Json(EntriesListResponse {
        counts,
        gap_summary,
        entries,
    }))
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
        complement: None,
        shared_with: Vec::new(),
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

async fn load_member_entry(
    db: impl DbExec<'_>,
    entry_id: i64,
    member_id: i64,
) -> AppResult<EntryWithBudgetAccountRow> {
    db::query_as(
        "SELECT te.id, te.entry_date, te.entry_type, te.description, \
         te.total_amount, te.currency, te.other_share, te.match_status, tc.budget_account_id \
         FROM tricount_entry te \
         JOIN tricount_connection tc ON tc.id = te.connection_id \
         WHERE te.id = $1 AND tc.member_id = $2",
    )
    .bind(entry_id)
    .bind(member_id)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| AppError::NotFound("Tricount entry not found".to_owned()))
}

/// Bank transactions that can pay an entry, the likeliest first, or those that contain `q`.
/// `covered`, in the entry's currency, is what the transactions already chosen add up to: the
/// ranking then looks for the rest. By default, it is what the linked ones add up to.
async fn entry_candidates(
    State(state): State<AppState>,
    auth: Auth,
    Path(entry_id): Path<i64>,
    RawQuery(query): RawQuery,
) -> AppResult<axum::Json<Vec<ReviewCandidateDto>>> {
    let params = Params::parse(query.as_deref());
    let typed = params.string("q").unwrap_or_default();
    let search_q = Some(matching::normalize_text(&typed)).filter(|s| !s.is_empty());

    let covered: Option<Decimal> = params
        .string("covered")
        .map(|s| {
            s.trim()
                .parse()
                .ok()
                .filter(|d: &Decimal| !d.is_sign_negative())
                .ok_or_else(|| AppError::BadRequest("covered must be a positive amount".to_owned()))
        })
        .transpose()?;

    let today = state.clock.today();
    let prices = &*state.ledger.prices;
    let mut conn = state.db.pool_handle();

    let entry = load_member_entry(&mut conn, entry_id, auth.member_id).await?;
    let terms = shared::terms_of_member(&mut conn, auth.member_id).await?;
    let mut links = links_of_member(&mut conn, auth.member_id).await?;
    let groups = shared::groups(&links);
    let linked = links.remove(&entry.id).unwrap_or_default();
    // A transaction another entry explains is no candidate, unless the member searches for it to
    // share it between expenses. One of this entry is a candidate, see below.
    let shares_payments =
        search_q.is_some() && terms.get(&entry.id).is_some_and(shared::Terms::may_share);
    let others_linked: HashSet<i64> = links.values().flatten().copied().collect();
    let excluded: HashSet<i64> = links
        .iter()
        .filter(|(id, _)| !(shares_payments && terms.get(id).is_some_and(shared::Terms::may_share)))
        .flat_map(|(_, txs)| txs.iter().copied())
        .filter(|id| !linked.contains(id))
        .collect();

    let mut candidates = load_eligible_candidates(
        &mut conn,
        prices,
        today,
        auth.member_id,
        entry.budget_account_id,
        &excluded,
    )
    .await?;
    candidates = candidates_for(&entry.entry_type, &candidates);
    // Cash pays one expense only: neither side of such a share is offered.
    let (wallet, _) = cash::converted(&mut conn, auth.member_id).await?;
    let holds_cash = shared::holds_cash(&mut conn, wallet, &linked).await?;
    candidates.retain(|c| {
        !others_linked.contains(&c.tx_id)
            || linked.contains(&c.tx_id)
            || !(holds_cash || Some(c.account_id) == wallet || cash::is_withdrawal(&c.description))
    });

    let total_eur = to_eur(prices, today, entry.total_amount, &entry.currency).await;
    let other_eur = to_eur(prices, today, entry.other_share, &entry.currency).await;
    let covered_eur = match covered {
        Some(covered) => to_eur(prices, today, covered, &entry.currency).await,
        None => candidates
            .iter()
            .filter(|c| linked.contains(&c.tx_id))
            .map(|c| c.abs_amount_eur)
            .sum(),
    };
    // What the other expenses of a shared payment take out of what is chosen.
    let mut taken_by_others = Decimal::ZERO;
    let own_group = groups.iter().find(|g| g.entry_ids.contains(&entry.id));
    for other in own_group
        .iter()
        .flat_map(|g| &g.entry_ids)
        .filter(|id| **id != entry.id)
        .filter_map(|id| terms.get(id))
    {
        taken_by_others += to_eur(prices, today, other.total_amount, &other.currency).await;
    }
    let missing_eur = total_eur - (covered_eur - taken_by_others);
    let target_eur = if missing_eur < GAP_THRESHOLD {
        total_eur
    } else {
        missing_eur
    };

    let mut out: Vec<ReviewCandidateDto> = if let Some(q) = search_q.as_deref() {
        let mut matched: Vec<(&BankCandidate, i64, bool)> = candidates
            .iter()
            .filter_map(|c| {
                let text = format!(
                    "{} {} {}",
                    c.description,
                    c.merchant_label.as_deref().unwrap_or_default(),
                    c.account_name
                );
                let by_text = matching::normalize_text(&text).contains(q);
                let complement = c.complement.iter().flat_map(|p| [p.charge, p.refund]);
                let by_amount = std::iter::once(c.raw_amount)
                    .chain(complement)
                    .any(|amount| amount_matches(&typed, amount));
                (by_text || by_amount).then(|| {
                    let day_diff = matching::effective_day_diff(c, entry.entry_date);
                    (c, day_diff, by_text)
                })
            })
            .collect();
        matched.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.date.cmp(&a.0.date)));
        // Each kind has its own room: an amount never pushes a label out.
        let (mut texts, mut amounts) = (0, 0);
        matched.retain(|(_, _, by_text)| {
            let seen = if *by_text { &mut texts } else { &mut amounts };
            *seen += 1;
            *seen <= 15
        });
        matched
            .into_iter()
            .map(|(c, day_diff, _)| {
                let score = (100 - (day_diff.min(20) as i32) * 3).max(10);
                review_candidate(c, score, other_eur, covered_eur)
            })
            .collect()
    } else {
        let cand_by_id: HashMap<i64, &BankCandidate> =
            candidates.iter().map(|c| (c.tx_id, c)).collect();
        let mut ranked = rank_review_candidates(
            entry.entry_date,
            &entry.description,
            target_eur,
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
                Some(review_candidate(c, scored.score, other_eur, covered_eur))
            })
            .collect()
    };

    // Those already linked to this entry are listed with the entry.
    out.retain(|c| !linked.contains(&c.transaction_id) || covered.is_some());

    // A candidate another expense holds is weighed over its whole group.
    for candidate in &mut out {
        let id = candidate.transaction_id;
        let Some(group) = groups
            .iter()
            .find(|g| g.tx_ids.contains(&id) && g.entry_ids.iter().any(|e| *e != entry.id))
        else {
            continue;
        };
        let mut other = other_eur;
        let joined = groups
            .iter()
            .filter(|g| g.tx_ids.contains(&id) || g.entry_ids.contains(&entry.id))
            .flat_map(|g| &g.entry_ids)
            .filter(|e| **e != entry.id)
            .filter_map(|e| terms.get(e));
        for t in joined {
            other += to_eur(prices, today, t.other_share, &t.currency).await;
        }
        let mut total = Decimal::ZERO;
        let mut extra = Decimal::ZERO;
        for leg in load_legs(&mut conn, &group.tx_ids).await? {
            let eur = signed_eur(prices, today, leg.amount, &leg.native_currency).await;
            total += eur;
            if leg.id != id && !linked.contains(&leg.id) {
                extra += eur;
            }
        }
        let mut claimed = Decimal::ZERO;
        for t in group
            .entry_ids
            .iter()
            .filter(|e| **e != entry.id)
            .filter_map(|e| terms.get(e))
        {
            claimed += to_eur(prices, today, t.total_amount, &t.currency).await;
        }
        let Some(bank) = candidates.iter().find(|c| c.tx_id == id) else {
            continue;
        };
        let weighed = review_candidate(bank, candidate.score, other, covered_eur + extra.abs());
        *candidate = ReviewCandidateDto {
            linked_to: shared_entries(group, &terms, entry.id),
            remaining_amount: Some(set_scale(total.abs() - claimed, 2, HALF_UP)),
            ..weighed
        };
    }

    Ok(axum::Json(out))
}

/// Only the sync decides what a co-payer's expense or a reimbursement is linked to.
fn require_self_paid(match_status: &str) -> AppResult<()> {
    if matches!(
        Role::of_status(match_status),
        Role::CoPayer | Role::Settlement
    ) {
        return Err(AppError::BadRequest(
            "Co-payer imported entries and settlements are linked by the sync only".to_owned(),
        ));
    }
    Ok(())
}

/// More transactions than one purchase is ever paid with.
const MAX_LINKS: usize = 20;

/// What the member asks for the transactions of an entry.
enum LinkChange {
    Replace(Vec<i64>),
    Add(Vec<i64>),
    Remove(i64),
    /// Not paid from a followed account: no link, and none looked for.
    Ignore,
}

/// Applies a change made by hand, then computes the share again on the links left. A transaction
/// taken off the entry is refused for it from then on, until the member links it again.
async fn relink(
    state: &AppState,
    member_id: i64,
    entry_id: i64,
    change: LinkChange,
) -> AppResult<StatusCode> {
    let today = state.clock.today();
    let now = state.clock.now();
    let prices = &*state.ledger.prices;

    // The rates are read before the write transaction (SQLite one-writer rule).
    cash::prefetch(state, member_id).await?;
    let mut conn = state.db.pool_handle();
    let entry = load_member_entry(&mut conn, entry_id, member_id).await?;
    require_self_paid(&entry.match_status)?;
    let terms = shared::terms_of_member(&mut conn, member_id).await?;
    let mut links = links_of_member(&mut conn, member_id).await?;
    let old_group = shared::groups(&links)
        .into_iter()
        .find(|g| g.entry_ids.contains(&entry.id));
    let old = links.remove(&entry.id).unwrap_or_default();
    let taken: HashSet<i64> = links.values().flatten().copied().collect();
    // Held by an entry that cannot share it, or by any when this one cannot.
    let may_share = terms.get(&entry.id).is_some_and(shared::Terms::may_share);
    let blocked: HashSet<i64> = links
        .iter()
        .filter(|(id, _)| !may_share || !terms.get(id).is_some_and(shared::Terms::may_share))
        .flat_map(|(_, txs)| txs.iter().copied())
        .chain(shared::linked_by_others(&mut conn, member_id).await?)
        .collect();

    let is_ignored = matches!(change, LinkChange::Ignore);
    let removed_id = match change {
        LinkChange::Remove(id) => Some(id),
        _ => None,
    };
    let mut wanted = match change {
        LinkChange::Replace(ids) => ids,
        LinkChange::Add(ids) => old.iter().copied().chain(ids).collect(),
        LinkChange::Remove(id) if old.contains(&id) => {
            old.iter().copied().filter(|o| *o != id).collect()
        }
        LinkChange::Remove(_) => {
            return Err(AppError::NotFound(
                "This transaction is not linked to this Tricount entry".to_owned(),
            ));
        }
        LinkChange::Ignore => Vec::new(),
    };
    // A Swile charge and its cancellation are linked, and freed, together.
    let accounts = accounts::find_visible_by_member(&mut conn, member_id).await?;
    let account_ids: Vec<i64> = accounts.iter().map(|a| a.id).collect();
    let pairs = swile::pairs_of_accounts(&mut conn, &account_ids).await?;
    let is_expense = !entry.entry_type.eq_ignore_ascii_case("INCOME");
    for pair in &pairs {
        if removed_id.is_some_and(|id| pair.holds(id)) {
            wanted.retain(|id| !pair.holds(*id));
            continue;
        }
        if !is_expense || !wanted.iter().any(|id| pair.holds(*id)) {
            continue;
        }
        // A row linked alone before is completed when that is possible, and left as it is when not.
        let is_new = wanted.iter().any(|id| pair.holds(*id) && !old.contains(id));
        let completes = !pair.net().is_zero()
            && !taken.contains(&pair.charge_id)
            && !taken.contains(&pair.refund_id);
        if is_new || completes {
            wanted.extend([pair.charge_id, pair.refund_id]);
        }
    }
    let mut seen = HashSet::new();
    wanted.retain(|id| seen.insert(*id));
    if wanted.len() > MAX_LINKS {
        return Err(AppError::BadRequest(format!(
            "A Tricount entry is linked to at most {MAX_LINKS} transactions"
        )));
    }

    let (wallet, credited) = cash::converted(&mut conn, member_id).await?;
    for tx_id in wanted.iter().filter(|id| !old.contains(id)) {
        let bank_tx = transactions::find_by_id_and_member(&mut conn, *tx_id, member_id)
            .await?
            .ok_or_else(|| AppError::NotFound("Transaction not found".to_owned()))?;
        if entry.budget_account_id == Some(bank_tx.account_id) {
            return Err(AppError::BadRequest(
                "Cannot link a self-paid Tricount entry to the Tricount co-payer account"
                    .to_owned(),
            ));
        }
        if credited.contains(tx_id) || (Some(bank_tx.account_id) == wallet && !bank_tx.is_manual) {
            return Err(AppError::coded(
                StatusCode::BAD_REQUEST,
                "CASH_WITHDRAWAL_LINKED",
                "This withdrawal is in the cash wallet: use « Paid in cash »",
            ));
        }
        let pair = pairs.iter().find(|p| p.holds(*tx_id));
        if pair.is_some_and(|p| p.net().is_zero()) {
            return Err(AppError::BadRequest(
                "Swile cancelled this charge in full: it paid nothing".to_owned(),
            ));
        }
        // The cancellation of a charge comes with it, against its direction.
        let cancels = pair.is_some_and(|p| {
            p.refund_id == *tx_id && moves_like(&entry.entry_type, -bank_tx.amount)
        });
        if bank_tx.amount.is_zero() || (!cancels && !moves_like(&entry.entry_type, bank_tx.amount))
        {
            return Err(AppError::BadRequest(
                "An expense is linked to a debit, an income to a credit".to_owned(),
            ));
        }
        if blocked.contains(tx_id) {
            return Err(AppError::BadRequest(
                "This transaction is already linked to another Tricount entry".to_owned(),
            ));
        }
    }

    // A new link must not leave cash in a payment shared between expenses.
    let mut after = links.clone();
    after.insert(entry.id, wanted.clone());
    if wanted.iter().any(|id| !old.contains(id))
        && let Some(group) = shared::groups(&after)
            .into_iter()
            .find(|g| g.entry_ids.len() > 1 && g.entry_ids.contains(&entry.id))
        && shared::holds_cash(&mut conn, wallet, &group.tx_ids).await?
    {
        return Err(AppError::coded(
            StatusCode::BAD_REQUEST,
            "TRICOUNT_CASH_NOT_SHARED",
            "A withdrawal or a cash line pays one expense only",
        ));
    }

    let old_legs = load_legs(&mut conn, &old).await?;
    let affected: HashSet<i64> = old_group
        .iter()
        .flat_map(|g| g.tx_ids.iter().copied())
        .chain(wanted.iter().copied())
        .collect();
    // What links by hand had computed, to tell it from a share the member typed: for this entry
    // and for those it joins.
    let mut before = links.clone();
    before.insert(entry.id, old.clone());
    let manual = |id: &i64| {
        terms
            .get(id)
            .is_some_and(|t| t.match_status == "MATCHED_MANUAL")
    };
    let mut prior = HashMap::new();
    for group in shared::groups(&before) {
        if group.tx_ids.iter().any(|id| affected.contains(id)) && group.entry_ids.iter().any(manual)
        {
            let (_, share) =
                shared::share_of_group(&mut conn, prices, today, &terms, &group).await?;
            prior.extend(group.tx_ids.iter().map(|id| (*id, share)));
        }
    }
    let old_share = old.first().and_then(|id| prior.get(id).copied());

    let mut tx = state.db.begin().await?;
    let touched: Vec<i64> = affected.iter().copied().collect();
    swile::give_category_back(&mut tx, &touched).await?;
    let removed: Vec<&Leg> = old_legs
        .iter()
        .filter(|leg| !wanted.contains(&leg.id))
        .collect();
    // One another expense still holds keeps its share, computed again below.
    let released = removed
        .iter()
        .copied()
        .filter(|leg| !taken.contains(&leg.id));
    release_legs(&mut tx, released, old_share).await?;

    let (status, score) = if is_ignored {
        ("IGNORED", None)
    } else if wanted.is_empty() {
        ("NEEDS_REVIEW", None)
    } else {
        ("MATCHED_MANUAL", Some(100))
    };
    db::query(
        "UPDATE tricount_entry SET match_status = $2, match_score = $3, updated_at = $4 \
         WHERE id = $1",
    )
    .bind(entry.id)
    .bind(status)
    .bind(score)
    .bind(now)
    .execute(&mut tx)
    .await?;
    set_links(&mut tx, entry.id, &wanted, now).await?;
    shared::reweigh(&mut tx, prices, today, member_id, &prior, |g| {
        g.tx_ids.iter().any(|id| affected.contains(id))
    })
    .await?;

    if !is_ignored {
        for leg in &removed {
            db::query(
                "INSERT INTO tricount_entry_rejection (entry_id, transaction_id, created_at) \
                 VALUES ($1, $2, $3) ON CONFLICT (entry_id, transaction_id) DO NOTHING",
            )
            .bind(entry.id)
            .bind(leg.id)
            .bind(now)
            .execute(&mut tx)
            .await?;
        }
    }
    db::query(
        "DELETE FROM tricount_entry_rejection WHERE entry_id = $1 AND transaction_id = ANY($2)",
    )
    .bind(entry.id)
    .bind(&wanted)
    .execute(&mut tx)
    .await?;

    tx.commit().await?;
    cash::reconcile_logged(state, member_id).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn manual_match_entry(
    State(state): State<AppState>,
    auth: Auth,
    Path(entry_id): Path<i64>,
    Json(req): Json<LinkRequest>,
) -> AppResult<StatusCode> {
    let change = LinkChange::Replace(req.ids());
    relink(&state, auth.member_id, entry_id, change).await
}

async fn add_entry_transactions(
    State(state): State<AppState>,
    auth: Auth,
    Path(entry_id): Path<i64>,
    Json(req): Json<LinkRequest>,
) -> AppResult<StatusCode> {
    let change = LinkChange::Add(req.ids());
    relink(&state, auth.member_id, entry_id, change).await
}

async fn remove_entry_transaction(
    State(state): State<AppState>,
    auth: Auth,
    Path((entry_id, tx_id)): Path<(i64, i64)>,
) -> AppResult<StatusCode> {
    let change = LinkChange::Remove(tx_id);
    relink(&state, auth.member_id, entry_id, change).await
}

async fn unlink_entry(
    State(state): State<AppState>,
    auth: Auth,
    Path(entry_id): Path<i64>,
) -> AppResult<StatusCode> {
    let change = LinkChange::Replace(Vec::new());
    relink(&state, auth.member_id, entry_id, change).await
}

async fn ignore_entry(
    State(state): State<AppState>,
    auth: Auth,
    Path(entry_id): Path<i64>,
) -> AppResult<StatusCode> {
    relink(&state, auth.member_id, entry_id, LinkChange::Ignore).await
}

/// An expense to correct in Tricount, checked against what the bank shows for it.
struct Correction {
    entry: EntryRow,
    legs: Vec<Leg>,
    bank_total: Decimal,
}

/// What a shared payment does not allow.
fn shared_payment(detail: &'static str) -> AppError {
    AppError::coded(StatusCode::BAD_REQUEST, "TRICOUNT_SHARED_PAYMENT", detail)
}

/// Checks each entry the member wants corrected, in their order. Nothing is sent yet.
async fn plan_corrections(
    state: &AppState,
    connection: &ConnectionRow,
    entry_ids: &[i64],
    max_diff_eur: Option<Decimal>,
) -> AppResult<Vec<(i64, AppResult<Correction>)>> {
    let mut conn = state.db.pool_handle();
    let rows: Vec<EntryRow> = db::query_as(
        "SELECT id, external_uuid, entry_date, entry_type, description, \
         payer_name, total_amount, currency, self_share, other_share, match_status, match_score \
         FROM tricount_entry WHERE connection_id = $1 AND id = ANY($2)",
    )
    .bind(connection.id)
    .bind(entry_ids)
    .fetch_all(&mut conn)
    .await?;
    let mut rows: HashMap<i64, EntryRow> = rows.into_iter().map(|r| (r.id, r)).collect();
    let mut links = links_of_member(&mut conn, connection.member_id).await?;
    let shared: HashSet<i64> = shared::groups(&links)
        .into_iter()
        .filter(|g| g.entry_ids.len() > 1)
        .flat_map(|g| g.entry_ids)
        .collect();

    let mut seen = HashSet::new();
    let mut planned = Vec::new();
    for id in entry_ids.iter().copied().filter(|id| seen.insert(*id)) {
        let correction = match rows.remove(&id) {
            None => Err(AppError::NotFound("Tricount entry not found".to_owned())),
            // The payment is no single expense's amount.
            Some(_) if shared.contains(&id) => Err(shared_payment(
                "This payment is shared between several expenses: correct their amounts in Tricount",
            )),
            Some(entry) => {
                let tx_ids = links.remove(&id).unwrap_or_default();
                let legs = load_legs(&mut conn, &tx_ids).await?;
                plan_correction(state, entry, legs, max_diff_eur).await
            }
        };
        planned.push((id, correction));
    }
    Ok(planned)
}

async fn plan_correction(
    state: &AppState,
    entry: EntryRow,
    legs: Vec<Leg>,
    max_diff_eur: Option<Decimal>,
) -> AppResult<Correction> {
    let refuse = |reason: &str| Err(AppError::BadRequest(reason.to_owned()));
    if entry.entry_type != "NORMAL" {
        return refuse("Only an expense can be corrected, not an income or a reimbursement");
    }
    if Role::of_status(&entry.match_status) != Role::SelfPaid || legs.is_empty() {
        return refuse("This expense is not linked to a bank transaction");
    }
    let euro_if_blank = |currency: &str| match currency.trim() {
        "" => "EUR".to_owned(),
        code => code.to_uppercase(),
    };
    let currency = euro_if_blank(&entry.currency);
    if legs
        .iter()
        .any(|leg| euro_if_blank(&leg.native_currency) != currency)
    {
        return refuse("The bank transaction is in another currency than the expense");
    }
    let paid = legs.iter().map(|leg| leg.amount).sum::<Decimal>().abs();
    let bank_total = set_scale(paid, 2, HALF_UP);
    let diff = (entry.total_amount - bank_total).abs();
    if bank_total <= Decimal::ZERO || diff < Decimal::new(1, 2) {
        return refuse("This expense already has the amount of the bank");
    }
    if let Some(max) = max_diff_eur {
        let prices = &*state.ledger.prices;
        if to_eur(prices, state.clock.today(), diff, &currency).await > max {
            return refuse("The gap is wider than the limit");
        }
    }
    Ok(Correction {
        entry,
        legs,
        bank_total,
    })
}

/// Writes the planned corrections to Tricount, within one session, then each one to Picsou as soon
/// as Tricount took it. Without a valid one, Tricount is not called.
async fn run_corrections(
    state: &AppState,
    connection: &ConnectionRow,
    planned: Vec<(i64, AppResult<Correction>)>,
) -> AppResult<Vec<(i64, AppResult<CorrectionDto>)>> {
    let mut editor = None;
    let mut done = Vec::with_capacity(planned.len());
    // Once bunq asks to slow down, the rest of the batch would only make it worse.
    let mut slow_down: Option<String> = None;
    for (id, correction) in planned {
        let result = match (correction, &slow_down) {
            (Err(refused), _) => Err(refused),
            (Ok(_), Some(reason)) => Err(AppError::status(
                StatusCode::TOO_MANY_REQUESTS,
                reason.clone(),
            )),
            (Ok(correction), None) => {
                let editor = match &mut editor {
                    Some(open) => open,
                    none => none.insert(
                        RegistryEditor::open(tricount_base_url(state), &connection.public_key)
                            .await?,
                    ),
                };
                let written = editor
                    .set_total(
                        &correction.entry.external_uuid,
                        correction.entry.total_amount,
                        correction.bank_total,
                    )
                    .await;
                match written {
                    Ok(entry) => store_correction(state, connection, correction, &entry).await,
                    Err(e) => {
                        if let AppError::Status {
                            status: StatusCode::TOO_MANY_REQUESTS,
                            detail,
                        } = &e
                        {
                            slow_down = Some(detail.clone());
                        }
                        Err(e)
                    }
                }
            }
        };
        done.push((id, result));
    }
    Ok(done)
}

/// Gives the entry its new amounts, and its transactions the share that follows from them.
async fn store_correction(
    state: &AppState,
    connection: &ConnectionRow,
    correction: Correction,
    written: &ParsedEntry,
) -> AppResult<CorrectionDto> {
    let Correction { entry, legs, .. } = correction;
    let (self_share, other_share) = written.shares_for(&connection.self_alias);
    let today = state.clock.today();
    let prices = &*state.ledger.prices;

    // Converted before the write transaction (SQLite one-writer rule).
    let old_share = if entry.match_status == "MATCHED_MANUAL" {
        let other_eur = to_eur(prices, today, entry.other_share, &entry.currency).await;
        Some(share_of_legs(prices, today, &legs, other_eur).await)
    } else {
        None
    };
    let other_eur = to_eur(prices, today, other_share, &entry.currency).await;
    let share = share_of_legs(prices, today, &legs, other_eur).await;

    let mut tx = state.db.begin().await?;
    db::query(
        "UPDATE tricount_entry SET total_amount = $2, self_share = $3, other_share = $4, \
         updated_at = $5 WHERE id = $1",
    )
    .bind(entry.id)
    .bind(written.total_amount)
    .bind(self_share)
    .bind(other_share)
    .bind(state.clock.now())
    .execute(&mut tx)
    .await?;
    for leg in legs.iter().filter(|leg| !leg.is_typed(old_share)) {
        set_link_share(&mut tx, leg.id, share).await?;
    }
    tx.commit().await?;
    cash::reconcile_logged(state, connection.member_id).await;

    Ok(CorrectionDto {
        entry_id: entry.id,
        old_amount: entry.total_amount.normalize(),
        new_amount: written.total_amount.normalize(),
        old_self_share: entry.self_share.normalize(),
        new_self_share: self_share.normalize(),
        old_other_share: entry.other_share.normalize(),
        new_other_share: other_share.normalize(),
    })
}

/// Gives an expense the amount its bank transactions add up to, in Tricount and in Picsou.
async fn apply_bank_amount(
    State(state): State<AppState>,
    auth: Auth,
    Path((id, entry_id)): Path<(i64, i64)>,
) -> AppResult<axum::Json<CorrectionDto>> {
    let connection = load_connection(&state.db, id, auth.member_id).await?;
    let planned = plan_corrections(&state, &connection, &[entry_id], None).await?;
    let done = run_corrections(&state, &connection, planned).await?;
    let (_, result) = done
        .into_iter()
        .next()
        .ok_or_else(|| AppError::internal("no result for the corrected entry"))?;
    result.map(axum::Json)
}

/// The same for several expenses. One that cannot be corrected does not stop the others.
async fn apply_bank_amounts(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(req): Json<BulkCorrectionRequest>,
) -> AppResult<axum::Json<BulkCorrectionResponse>> {
    let connection = load_connection(&state.db, id, auth.member_id).await?;
    let entry_ids = req.entry_ids.unwrap_or_default();
    let planned = plan_corrections(&state, &connection, &entry_ids, req.max_diff_eur).await?;

    let mut response = BulkCorrectionResponse {
        succeeded: Vec::new(),
        failed: Vec::new(),
    };
    for (entry_id, result) in run_corrections(&state, &connection, planned).await? {
        match result {
            Ok(correction) => response.succeeded.push(correction),
            Err(e) => {
                tracing::warn!("Tricount entry {entry_id} was not corrected: {e}");
                response.failed.push(FailedCorrectionDto {
                    entry_id,
                    error: e.problem().detail.unwrap_or_default(),
                });
            }
        }
    }
    Ok(axum::Json(response))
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
    cash::prefetch(&state, auth.member_id).await?;
    let mut tx = state.db.begin().await?;
    let conn_row = load_connection(&mut tx, id, auth.member_id).await?;

    let entry_ids: HashSet<i64> =
        db::query_scalar("SELECT id FROM tricount_entry WHERE connection_id = $1")
            .bind(conn_row.id)
            .fetch_all(&mut tx)
            .await?
            .into_iter()
            .collect();
    let mut freed = HashSet::new();
    for (entry_id, linked) in links_of_member(&mut tx, auth.member_id).await? {
        if entry_ids.contains(&entry_id) {
            swile::give_category_back(&mut tx, &linked).await?;
            freed.extend(linked);
        }
    }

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
    // A payment another Tricount shares is weighed again on what is left.
    shared::reweigh(
        &mut tx,
        &*state.ledger.prices,
        state.clock.today(),
        auth.member_id,
        &HashMap::new(),
        |g| g.tx_ids.iter().any(|id| freed.contains(id)),
    )
    .await?;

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
