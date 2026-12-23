//! Native Swile connector (meal vouchers / titres-restaurant).
//!
//! Creates and links a dedicated budget-only checking account (`Swile (Titres-restaurant)`,
//! `exclude_from_net_worth = true`, `institution_name = 'Swile'`, `currency = 'EUR'`) so meal
//! voucher spending and top-ups stay out of net worth while feeding Budget, Cashflow, Envelopes,
//! Transactions, and Tricount matching.
//!
//! Supports two clean ingestion paths without any anti-bot / CAPTCHA bypass:
//! - Mode A: Direct Swile API sync using an encrypted session token (Bearer / Cookie, ideal for
//!   Passkey accounts) or standard OAuth2 email + password, then the code Swile e-mails
//!   (`connect/start`, `connect/verify`).
//! - Mode B: Direct JSON or CSV operation import with strict `external_id` deduplication.

pub mod client;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use chrono::{DateTime, TimeDelta, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::auth::Auth;
use crate::connectors::tricount;
use crate::db::{self, DbFromRow};
use crate::error::{AppError, AppResult};
use crate::http::json::{Errors, Json, Validate};
use crate::ledger::accounts::NewAccount;
use crate::ledger::model::{AccountType, NewTransaction};
use crate::ledger::sidecar::{SourceSyncResult, SyncStatus};
use crate::ledger::valuation::{self, SnapshotContext};
use crate::ledger::{accounts, categorize, transactions};
use crate::routes::Routes;

use self::client::{
    LoginOutcome, SwileClient, SwileClientError, SwileFetchResult, SwileOperation,
    SwileStoredSession, SwileWalletSummary, parse_import_payload, stored_wallets,
};

pub const SOURCE: &str = "swile";
const ACCOUNT_NAME: &str = "Swile (Titres-restaurant)";
const INSTITUTION_NAME: &str = "Swile";
const ACCOUNT_COLOR: &str = "#1D1D1B";

pub fn register(routes: &mut Routes) {
    routes
        .get("/api/swile/status", get_status)
        .post("/api/swile/connect", connect)
        .post("/api/swile/connect/start", start_connect)
        .post("/api/swile/connect/verify", verify_connect)
        .post("/api/swile/sync", sync_connection)
        .post("/api/swile/import", import_operations)
        .delete("/api/swile/connection", disconnect);
}

#[derive(Debug, Clone, DbFromRow)]
struct SwileConnectionRow {
    id: i64,
    account_id: Option<i64>,
    auth_mode: String,
    email: Option<String>,
    encrypted_session: Option<String>,
    last_balance_eur: Option<Decimal>,
    last_synced_at: Option<DateTime<Utc>>,
    last_error: Option<String>,
    wallets_json: Option<String>,
}

impl SwileConnectionRow {
    /// The wallets of the last sync that could read them; none before it.
    fn wallets(&self) -> Vec<SwileWalletSummary> {
        self.wallets_json
            .as_deref()
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or_default()
    }
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SwileStatusResponse {
    pub connected: bool,
    pub auth_mode: Option<String>,
    pub email: Option<String>,
    pub account_id: Option<i64>,
    pub account_name: Option<String>,
    pub exclude_from_net_worth: bool,
    #[serde(with = "rust_decimal::serde::arbitrary_precision_option")]
    pub current_balance: Option<Decimal>,
    pub transaction_count: i64,
    pub last_synced_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub has_stored_token: bool,
    /// What makes the balance, one entry per wallet; empty until a sync reads them.
    pub wallets: Vec<SwileWalletSummary>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SwileSyncResponse {
    pub imported: i64,
    pub skipped_duplicates: i64,
    pub total_parsed: i64,
    pub status: SwileStatusResponse,
}

/// The login requests hold secrets, hence no `Debug`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwileConnectRequest {
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub otp_code: Option<String>,
}

impl Validate for SwileConnectRequest {
    fn validate(&self, errors: &mut Errors) {
        let has_token = self.token.as_deref().is_some_and(|s| !s.trim().is_empty());
        let has_email = self.email.as_deref().is_some_and(|s| !s.trim().is_empty());
        let has_password = self
            .password
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        if !has_token && !(has_email && has_password) {
            errors.add(
                "token",
                "Provide either a session token or both email and password",
            );
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwileStartRequest {
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub account_name: Option<String>,
}

impl Validate for SwileStartRequest {
    fn validate(&self, errors: &mut Errors) {
        errors.not_blank("email", self.email.as_deref());
        errors.not_blank("password", self.password.as_deref());
        errors.size("accountName", self.account_name.as_deref(), 0, 100);
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwileVerifyRequest {
    #[serde(default)]
    pub challenge_id: Option<String>,
    #[serde(default)]
    pub otp_code: Option<String>,
}

impl Validate for SwileVerifyRequest {
    fn validate(&self, errors: &mut Errors) {
        errors.not_blank("challengeId", self.challenge_id.as_deref());
        errors.not_blank("otpCode", self.otp_code.as_deref());
    }
}

/// Either the connection is made (`sync`) or Swile e-mailed a code (`challengeId`).
#[derive(Debug, Serialize)]
#[serde(
    tag = "status",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum SwileStartResponse {
    Connected {
        sync: SwileSyncResponse,
    },
    OtpRequired {
        challenge_id: String,
        message: &'static str,
    },
}

const CHALLENGE_MINUTES: i64 = 10;

/// A login waiting for its e-mailed code. Holds the password, so it only ever lives in memory.
struct Challenge {
    member_id: i64,
    /// The HTTP identity (attempt, cookies) the first step used.
    client: SwileClient,
    email: String,
    password: String,
    account_name: Option<String>,
    expires_at: DateTime<Utc>,
}

#[derive(Default)]
struct Challenges(Mutex<HashMap<String, Arc<Challenge>>>);

impl Challenges {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Challenge>>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Replaces the member's pending login, if any.
    fn insert(&self, id: String, challenge: Challenge) {
        let mut pending = self.lock();
        pending.retain(|_, other| other.member_id != challenge.member_id);
        pending.insert(id, Arc::new(challenge));
    }

    fn find(&self, id: &str, member_id: i64, now: DateTime<Utc>) -> Option<Arc<Challenge>> {
        let mut pending = self.lock();
        pending.retain(|_, challenge| challenge.expires_at > now);
        pending
            .get(id)
            .filter(|challenge| challenge.member_id == member_id)
            .cloned()
    }

    fn remove(&self, id: &str) {
        self.lock().remove(id);
    }
}

fn challenges(state: &AppState) -> Arc<Challenges> {
    state
        .connectors
        .jobs
        .local::<Challenges>("swile-challenges")
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwileImportRequest {
    #[serde(default = "default_import_format")]
    pub format: String,
    pub content: String,
    #[serde(default)]
    pub current_balance: Option<Decimal>,
}

fn default_import_format() -> String {
    "auto".to_owned()
}

impl Validate for SwileImportRequest {
    fn validate(&self, errors: &mut Errors) {
        errors.not_blank("content", Some(&self.content));
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DisconnectQuery {
    #[serde(default)]
    pub delete_account: bool,
}

fn client_for(state: &AppState) -> SwileClient {
    SwileClient::new(
        state.config.sync_url("swile-api"),
        state.config.sync_url("swile-auth"),
        state.config.sync_url("swile-wallets"),
    )
}

fn map_client_error(err: SwileClientError) -> AppError {
    match err {
        SwileClientError::Unauthorized(m) => AppError::BadRequest(m),
        SwileClientError::AuthChallenge(m) => AppError::BadRequest(m),
        SwileClientError::BadInput(m) => AppError::BadRequest(m),
        SwileClientError::Upstream(m) => AppError::status(StatusCode::BAD_GATEWAY, m),
    }
}

async fn find_connection(
    state: &AppState,
    member_id: i64,
) -> AppResult<Option<SwileConnectionRow>> {
    let row = db::query_as::<SwileConnectionRow>(
        "SELECT id, account_id, auth_mode, email, encrypted_session, \
         last_balance_eur, last_synced_at, last_error, wallets_json \
         FROM swile_connection WHERE member_id = $1",
    )
    .bind(member_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(row)
}

/// Ensures the member has a dedicated, non-deleted `Swile (Titres-restaurant)` budget-only account
/// (`exclude_from_net_worth = true`) and returns its ID.
async fn ensure_swile_account(
    state: &AppState,
    member_id: i64,
    existing_account_id: Option<i64>,
    name: Option<&str>,
    now: DateTime<Utc>,
) -> AppResult<i64> {
    if let Some(acct_id) = existing_account_id {
        let alive: Option<i64> = db::query_scalar(
            "SELECT id FROM account WHERE id = $1 AND member_id = $2 AND deleted_at IS NULL",
        )
        .bind(acct_id)
        .bind(member_id)
        .fetch_optional(&state.db)
        .await?;
        if let Some(id) = alive {
            return Ok(id);
        }
    }
    // A disconnect can keep the account: a second one would import the whole history twice.
    let kept: Option<i64> = db::query_scalar(
        "SELECT id FROM account WHERE member_id = $1 AND provider = $2 AND deleted_at IS NULL \
         ORDER BY id LIMIT 1",
    )
    .bind(member_id)
    .bind(SOURCE)
    .fetch_optional(&state.db)
    .await?;
    if let Some(id) = kept {
        return Ok(id);
    }

    let mut draft = NewAccount::new(
        member_id,
        name.unwrap_or(ACCOUNT_NAME),
        AccountType::Checking,
    );
    draft.currency = "EUR".to_owned();
    draft.current_balance = Decimal::ZERO;
    draft.is_manual = false;
    draft.provider = Some(SOURCE.to_owned());
    draft.institution_name = Some(INSTITUTION_NAME.to_owned());
    draft.color = ACCOUNT_COLOR.to_owned();
    draft.exclude_from_net_worth = true;
    draft.last_synced_at = Some(now);
    let created = accounts::insert(&state.db, &draft, now).await?;
    Ok(created.id)
}

struct UpsertConnectionParams<'a> {
    member_id: i64,
    account_id: i64,
    auth_mode: &'a str,
    email: Option<&'a str>,
    encrypted_session: Option<&'a str>,
    last_balance_eur: Option<Decimal>,
    last_synced_at: Option<DateTime<Utc>>,
    last_error: Option<&'a str>,
    /// None keeps the stored ones.
    wallets: Option<&'a [SwileWalletSummary]>,
    now: DateTime<Utc>,
}

async fn upsert_connection(
    state: &AppState,
    params: UpsertConnectionParams<'_>,
) -> AppResult<SwileConnectionRow> {
    let wallets_json = params
        .wallets
        .map(stored_wallets)
        .transpose()
        .map_err(|e| AppError::Internal(format!("Failed to serialize Swile wallets: {e}")))?;
    if let Some(existing) = find_connection(state, params.member_id).await? {
        db::query(
            "UPDATE swile_connection \
             SET account_id = $2, auth_mode = $3, email = $4, encrypted_session = $5, \
                 last_balance_eur = $6, last_synced_at = $7, last_error = $8, updated_at = $9, \
                 wallets_json = COALESCE($10, wallets_json) \
             WHERE id = $1",
        )
        .bind(existing.id)
        .bind(params.account_id)
        .bind(params.auth_mode)
        .bind(params.email)
        .bind(params.encrypted_session)
        .bind(params.last_balance_eur)
        .bind(params.last_synced_at)
        .bind(params.last_error)
        .bind(params.now)
        .bind(&wallets_json)
        .execute(&state.db)
        .await?;
    } else {
        db::query(
            "INSERT INTO swile_connection \
             (member_id, account_id, auth_mode, email, encrypted_session, last_balance_eur, \
              last_synced_at, last_error, created_at, updated_at, wallets_json) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $9, $10)",
        )
        .bind(params.member_id)
        .bind(params.account_id)
        .bind(params.auth_mode)
        .bind(params.email)
        .bind(params.encrypted_session)
        .bind(params.last_balance_eur)
        .bind(params.last_synced_at)
        .bind(params.last_error)
        .bind(params.now)
        .bind(&wallets_json)
        .execute(&state.db)
        .await?;
    }
    find_connection(state, params.member_id)
        .await?
        .ok_or_else(|| AppError::Internal("Swile connection disappeared after upsert".into()))
}

async fn build_status(
    state: &AppState,
    member_id: i64,
    row: Option<&SwileConnectionRow>,
) -> AppResult<SwileStatusResponse> {
    let Some(row) = row else {
        return Ok(SwileStatusResponse {
            connected: false,
            auth_mode: None,
            email: None,
            account_id: None,
            account_name: None,
            exclude_from_net_worth: true,
            current_balance: None,
            transaction_count: 0,
            last_synced_at: None,
            last_error: None,
            has_stored_token: false,
            wallets: Vec::new(),
        });
    };

    let (account_id, account_name, exclude_from_net_worth, current_balance, tx_count) =
        if let Some(aid) = row.account_id {
            if let Some(acct) = accounts::find_by_id_and_member(&state.db, aid, member_id).await? {
                let count: i64 =
                    db::query_scalar("SELECT COUNT(*) FROM \"transaction\" WHERE account_id = $1")
                        .bind(acct.id)
                        .fetch_one(&state.db)
                        .await?;
                (
                    Some(acct.id),
                    Some(acct.name),
                    acct.exclude_from_net_worth,
                    Some(acct.current_balance.normalize()),
                    count,
                )
            } else {
                (
                    None,
                    None,
                    true,
                    row.last_balance_eur.map(|d| d.normalize()),
                    0,
                )
            }
        } else {
            (
                None,
                None,
                true,
                row.last_balance_eur.map(|d| d.normalize()),
                0,
            )
        };

    Ok(SwileStatusResponse {
        connected: account_id.is_some() || row.encrypted_session.is_some(),
        auth_mode: Some(row.auth_mode.clone()),
        email: row.email.clone(),
        account_id,
        account_name,
        exclude_from_net_worth,
        current_balance,
        transaction_count: tx_count,
        last_synced_at: row.last_synced_at,
        last_error: row.last_error.clone(),
        has_stored_token: row
            .encrypted_session
            .as_deref()
            .is_some_and(|s| !s.is_empty()),
        wallets: row.wallets(),
    })
}

#[derive(Debug, Clone, DbFromRow)]
struct ExistingSwileTx {
    id: i64,
    external_id: String,
    amount: Decimal,
    description: String,
    kind: Option<String>,
    is_manual: bool,
}

/// Inserts unseen Swile operations into `account_id` idempotently (deduplicated on `external_id`),
/// self-corrects existing rows whose synced amount/description/kind drifted (e.g. centimes→EUR),
/// applies Picsou's auto-categorization engine, updates the account balance, and removes the lines
/// of operations Swile now shows as failed.
async fn ingest_operations(
    state: &AppState,
    member_id: i64,
    account_id: i64,
    result: &SwileFetchResult,
    override_balance: Option<Decimal>,
    now: DateTime<Utc>,
) -> AppResult<(i64, i64, Option<Decimal>)> {
    let existing_rows: Vec<ExistingSwileTx> = db::query_as(
        "SELECT id, external_id, amount, description, type AS kind, is_manual \
         FROM \"transaction\" WHERE account_id = $1 AND external_id IS NOT NULL",
    )
    .bind(account_id)
    .fetch_all(&state.db)
    .await?;
    let accepted: HashSet<&str> = result
        .operations
        .iter()
        .map(|op| op.external_id.as_str())
        .collect();
    let refused: HashSet<&str> = result
        .refused
        .iter()
        .map(String::as_str)
        .filter(|id| !accepted.contains(id))
        .collect();
    let void: Vec<i64> = existing_rows
        .iter()
        .filter(|row| !row.is_manual && refused.contains(row.external_id.as_str()))
        .map(|row| row.id)
        .collect();
    if !void.is_empty() {
        tricount::delete_void_transactions(state, member_id, &void).await?;
        tracing::info!(
            account_id,
            removed = void.len(),
            "Removed refused Swile operations"
        );
    }
    // Words and counts only: what the real answers carry is still to be seen.
    tracing::info!(
        operations = ?result.operation_statuses,
        transactions = ?result.transaction_statuses,
        "Swile statuses"
    );

    let existing_by_ext: HashMap<String, ExistingSwileTx> = existing_rows
        .into_iter()
        .map(|row| (row.external_id.clone(), row))
        .collect();
    let mut processed: HashSet<String> = HashSet::with_capacity(result.operations.len());

    let kb = state.ledger.knowledge_base(&state.db).await?;
    let mut handle = state.db.pool_handle();
    let cat_ctx = categorize::load_context_on(&mut handle, kb, member_id, now).await?;

    let mut imported: i64 = 0;
    let mut skipped: i64 = 0;
    let mut updated: i64 = 0;

    for op in &result.operations {
        if !processed.insert(op.external_id.clone()) {
            skipped += 1;
            continue;
        }
        if let Some(existing) = existing_by_ext.get(&op.external_id) {
            let desired_kind = if op.is_topup || op.amount > Decimal::ZERO {
                "INCOME"
            } else {
                "EXPENSE"
            };
            let new_description = if op.description.trim().is_empty() {
                existing.description.as_str()
            } else {
                op.description.as_str()
            };
            let amount_changed = existing.amount != op.amount;
            let desc_changed = !op.description.trim().is_empty()
                && (existing.description.trim().is_empty()
                    || existing.description != op.description);
            let kind_changed = existing.kind.as_deref() != Some(desired_kind);
            if amount_changed || desc_changed || kind_changed {
                db::query(
                    "UPDATE \"transaction\" SET amount = $2, description = $3, type = $4 \
                     WHERE id = $1 AND account_id = $5",
                )
                .bind(existing.id)
                .bind(op.amount)
                .bind(new_description)
                .bind(desired_kind)
                .bind(account_id)
                .execute(&state.db)
                .await?;
                updated += 1;
            }
            skipped += 1;
            continue;
        }
        let mut draft = operation_to_transaction(account_id, op);
        categorize::auto_categorize(&mut draft, &cat_ctx);
        transactions::insert(&state.db, &draft, now).await?;
        imported += 1;
    }

    if updated > 0 {
        tracing::info!(
            account_id,
            updated,
            imported,
            skipped,
            "Self-corrected existing Swile transactions during sync"
        );
    }

    let final_balance = if let Some(bal) = override_balance.or(result.balance_eur) {
        db::query(
            "UPDATE account SET current_balance = $2, last_synced_at = $3, updated_at = $3 \
             WHERE id = $1 AND member_id = $4",
        )
        .bind(account_id)
        .bind(bal)
        .bind(now)
        .bind(member_id)
        .execute(&state.db)
        .await?;
        if let Some(account) =
            accounts::find_by_id_and_member(&state.db, account_id, member_id).await?
        {
            let ctx = SnapshotContext {
                prices: &*state.ledger.prices,
                today: state.clock.today(),
                now,
            };
            valuation::upsert_snapshot(&mut handle, &ctx, &account, bal, ctx.today).await?;
        }
        Some(bal)
    } else {
        db::query(
            "UPDATE account SET last_synced_at = $2, updated_at = $2 \
             WHERE id = $1 AND member_id = $3",
        )
        .bind(account_id)
        .bind(now)
        .bind(member_id)
        .execute(&state.db)
        .await?;
        accounts::find_by_id_and_member(&state.db, account_id, member_id)
            .await?
            .map(|a| a.current_balance)
    };

    Ok((imported, skipped, final_balance))
}

fn operation_to_transaction(account_id: i64, op: &SwileOperation) -> NewTransaction {
    let mut tx = NewTransaction::new(account_id, op.date, &op.description, op.amount);
    tx.kind = Some(if op.is_topup || op.amount > Decimal::ZERO {
        "INCOME".to_owned()
    } else {
        "EXPENSE".to_owned()
    });
    tx.counterparty = op.merchant_name.clone();
    tx.external_id = Some(op.external_id.clone());
    tx.native_currency = op.currency.clone();
    tx.is_manual = false;
    tx
}

async fn get_status(
    State(state): State<AppState>,
    auth: Auth,
) -> AppResult<axum::Json<SwileStatusResponse>> {
    let row = find_connection(&state, auth.member_id).await?;
    Ok(axum::Json(
        build_status(&state, auth.member_id, row.as_ref()).await?,
    ))
}

async fn connect(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<SwileConnectRequest>,
) -> AppResult<(StatusCode, axum::Json<SwileSyncResponse>)> {
    let client = client_for(&state);

    let (auth_mode, email, session) = if let Some(raw_token) = req
        .token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let sess = SwileClient::session_from_raw_token(raw_token).map_err(map_client_error)?;
        (
            "TOKEN",
            req.email
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            sess,
        )
    } else {
        let email = req.email.as_deref().unwrap_or_default().trim().to_owned();
        let password = req.password.as_deref().unwrap_or_default();
        let outcome = match req
            .otp_code
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(code) => client.verify_otp(&email, password, code).await,
            None => client.login(&email, password).await,
        };
        let LoginOutcome::Session(sess) = outcome.map_err(map_client_error)? else {
            return Err(AppError::BadRequest(
                "Swile requires a verification code: connect in two steps, or use a session token / JSON/CSV import."
                    .into(),
            ));
        };
        ("CREDENTIALS", Some(email), sess)
    };

    let saved = save_session(
        &state,
        auth.member_id,
        &client,
        &session,
        auth_mode,
        email.as_deref(),
        None,
    )
    .await?;
    Ok((StatusCode::CREATED, axum::Json(saved)))
}

/// First step of the e-mail login: connects at once, or answers that Swile e-mailed a code.
async fn start_connect(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<SwileStartRequest>,
) -> AppResult<axum::Json<SwileStartResponse>> {
    let client = client_for(&state);
    let email = req.email.unwrap_or_default().trim().to_owned();
    let password = req.password.unwrap_or_default();
    let account_name = req
        .account_name
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty());

    match client
        .login(&email, &password)
        .await
        .map_err(map_client_error)?
    {
        LoginOutcome::Session(session) => {
            let sync = save_session(
                &state,
                auth.member_id,
                &client,
                &session,
                "CREDENTIALS",
                Some(&email),
                account_name.as_deref(),
            )
            .await?;
            Ok(axum::Json(SwileStartResponse::Connected { sync }))
        }
        LoginOutcome::OtpRequired => {
            let challenge_id = uuid::Uuid::new_v4().to_string();
            let pending = challenges(&state);
            pending.insert(
                challenge_id.clone(),
                Challenge {
                    member_id: auth.member_id,
                    client,
                    email,
                    password,
                    account_name,
                    expires_at: state.clock.now() + TimeDelta::minutes(CHALLENGE_MINUTES),
                },
            );
            // The password must not outlive an abandoned login until somebody tries again.
            let id = challenge_id.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(CHALLENGE_MINUTES.unsigned_abs() * 60))
                    .await;
                pending.remove(&id);
            });
            Ok(axum::Json(SwileStartResponse::OtpRequired {
                challenge_id,
                message: "Swile sent a verification code by e-mail.",
            }))
        }
    }
}

/// Second step: sends the e-mailed code with the attempt and cookies of the first one.
async fn verify_connect(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<SwileVerifyRequest>,
) -> AppResult<(StatusCode, axum::Json<SwileSyncResponse>)> {
    let id = req.challenge_id.unwrap_or_default();
    let pending = challenges(&state);
    let challenge = pending
        .find(&id, auth.member_id, state.clock.now())
        .ok_or_else(|| {
            AppError::BadRequest(
                "This Swile login expired. Start again to receive a new code.".into(),
            )
        })?;
    let outcome = challenge
        .client
        .verify_otp(
            &challenge.email,
            &challenge.password,
            req.otp_code.unwrap_or_default().trim(),
        )
        .await;
    let session = match outcome {
        Ok(LoginOutcome::Session(session)) => session,
        // The challenge stays open for another try.
        Ok(LoginOutcome::OtpRequired) | Err(SwileClientError::Unauthorized(_)) => {
            return Err(AppError::BadRequest(
                "Swile did not accept this code. Enter the latest one it e-mailed or ask for another; otherwise use a session token or a JSON/CSV import."
                    .into(),
            ));
        }
        Err(err) => return Err(map_client_error(err)),
    };
    pending.remove(&id);
    let saved = save_session(
        &state,
        auth.member_id,
        &challenge.client,
        &session,
        "CREDENTIALS",
        Some(&challenge.email),
        challenge.account_name.as_deref(),
    )
    .await?;
    Ok((StatusCode::CREATED, axum::Json(saved)))
}

/// Checks a new session by fetching the operations, then stores it encrypted with its account.
async fn save_session(
    state: &AppState,
    member_id: i64,
    client: &SwileClient,
    session: &SwileStoredSession,
    auth_mode: &str,
    email: Option<&str>,
    account_name: Option<&str>,
) -> AppResult<SwileSyncResponse> {
    let now = state.clock.now();
    // Validate the session immediately by fetching operations before persisting credentials.
    let fetched = client
        .fetch_operations(session)
        .await
        .map_err(map_client_error)?;

    let plain_session = serde_json::to_string(session)
        .map_err(|e| AppError::Internal(format!("Failed to serialize Swile session: {e}")))?;
    let encrypted = state.crypto.encrypt(&plain_session)?;

    let existing = find_connection(state, member_id).await?;
    let account_id = ensure_swile_account(
        state,
        member_id,
        existing.and_then(|r| r.account_id),
        account_name,
        now,
    )
    .await?;

    let (imported, skipped, balance) =
        ingest_operations(state, member_id, account_id, &fetched, None, now).await?;

    let saved = upsert_connection(
        state,
        UpsertConnectionParams {
            member_id,
            account_id,
            auth_mode,
            email,
            encrypted_session: Some(&encrypted),
            last_balance_eur: balance,
            last_synced_at: Some(now),
            last_error: None,
            wallets: fetched.wallets.as_deref(),
            now,
        },
    )
    .await?;

    let status = build_status(state, member_id, Some(&saved)).await?;
    Ok(SwileSyncResponse {
        imported,
        skipped_duplicates: skipped,
        total_parsed: i64::try_from(fetched.operations.len()).unwrap_or(0),
        status,
    })
}

/// Fetches the operations; on an expired session, renews it once with its refresh token and keeps
/// the new one at once: Swile may already have revoked the old pair.
async fn fetch_renewing(
    state: &AppState,
    row: &mut SwileConnectionRow,
    session: &SwileStoredSession,
) -> Result<SwileFetchResult, SwileClientError> {
    let client = client_for(state);
    let expired = match client.fetch_operations(session).await {
        Err(err @ SwileClientError::Unauthorized(_)) => err,
        other => return other,
    };
    let Some(refresh_token) = session.refresh_token.as_deref() else {
        return Err(expired);
    };
    let renewed = match client.refresh(refresh_token).await {
        Ok(renewed) => renewed,
        Err(SwileClientError::Upstream(m)) => return Err(SwileClientError::Upstream(m)),
        Err(_) => return Err(expired),
    };
    let store = async {
        let plain = serde_json::to_string(&renewed)
            .map_err(|e| AppError::Internal(format!("Failed to serialize Swile session: {e}")))?;
        let encrypted = state.crypto.encrypt(&plain)?;
        db::query(
            "UPDATE swile_connection SET encrypted_session = $2, updated_at = $3 WHERE id = $1",
        )
        .bind(row.id)
        .bind(&encrypted)
        .bind(state.clock.now())
        .execute(&state.db)
        .await?;
        AppResult::Ok(encrypted)
    };
    row.encrypted_session = Some(store.await.map_err(|e| {
        tracing::error!("Could not store the renewed Swile session: {e}");
        SwileClientError::Upstream("The renewed Swile session could not be stored".to_owned())
    })?);
    client.fetch_operations(&renewed).await
}

async fn sync_connection(
    State(state): State<AppState>,
    auth: Auth,
) -> AppResult<axum::Json<SwileSyncResponse>> {
    let row = find_connection(&state, auth.member_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Swile connection not found".into()))?;
    Ok(axum::Json(sync_stored(&state, auth.member_id, row).await?))
}

/// Syncs a connection with its stored session, the failure kept on it for the status.
async fn sync_stored(
    state: &AppState,
    member_id: i64,
    mut row: SwileConnectionRow,
) -> AppResult<SwileSyncResponse> {
    let now = state.clock.now();
    let Some(encrypted) = row.encrypted_session.as_deref().filter(|s| !s.is_empty()) else {
        return Err(AppError::BadRequest(
            "No stored Swile session token. Connect with a session token or import a JSON/CSV file."
                .into(),
        ));
    };

    let plain = state.crypto.decrypt(encrypted).map_err(|_| {
        AppError::BadRequest(
            "Stored Swile session could not be decrypted; please reconnect.".into(),
        )
    })?;
    let session: SwileStoredSession = serde_json::from_str(&plain).map_err(|_| {
        AppError::BadRequest("Stored Swile session is malformed; please reconnect.".into())
    })?;

    let fetched = match fetch_renewing(state, &mut row, &session).await {
        Ok(res) => res,
        Err(err) => {
            let msg = err.to_string();
            let _ = db::query(
                "UPDATE swile_connection SET last_error = $2, updated_at = $3 WHERE id = $1",
            )
            .bind(row.id)
            .bind(&msg)
            .bind(now)
            .execute(&state.db)
            .await;
            return Err(map_client_error(err));
        }
    };

    let account_id = ensure_swile_account(state, member_id, row.account_id, None, now).await?;
    let (imported, skipped, balance) =
        ingest_operations(state, member_id, account_id, &fetched, None, now).await?;

    let saved = upsert_connection(
        state,
        UpsertConnectionParams {
            member_id,
            account_id,
            auth_mode: &row.auth_mode,
            email: row.email.as_deref(),
            encrypted_session: row.encrypted_session.as_deref(),
            last_balance_eur: balance,
            last_synced_at: Some(now),
            last_error: None,
            wallets: fetched.wallets.as_deref(),
            now,
        },
    )
    .await?;

    let status = build_status(state, member_id, Some(&saved)).await?;
    Ok(SwileSyncResponse {
        imported,
        skipped_duplicates: skipped,
        total_parsed: i64::try_from(fetched.operations.len()).unwrap_or(0),
        status,
    })
}

async fn import_operations(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<SwileImportRequest>,
) -> AppResult<axum::Json<SwileSyncResponse>> {
    let now = state.clock.now();
    let parsed = parse_import_payload(&req.format, &req.content).map_err(map_client_error)?;

    let existing = find_connection(&state, auth.member_id).await?;
    let account_id = ensure_swile_account(
        &state,
        auth.member_id,
        existing.as_ref().and_then(|r| r.account_id),
        None,
        now,
    )
    .await?;

    let (imported, skipped, balance) = ingest_operations(
        &state,
        auth.member_id,
        account_id,
        &parsed,
        req.current_balance,
        now,
    )
    .await?;

    let auth_mode = existing
        .as_ref()
        .map(|r| r.auth_mode.as_str())
        .unwrap_or("IMPORT");
    let saved = upsert_connection(
        &state,
        UpsertConnectionParams {
            member_id: auth.member_id,
            account_id,
            auth_mode,
            email: existing.as_ref().and_then(|r| r.email.as_deref()),
            encrypted_session: existing
                .as_ref()
                .and_then(|r| r.encrypted_session.as_deref()),
            last_balance_eur: balance,
            last_synced_at: Some(now),
            last_error: None,
            wallets: None,
            now,
        },
    )
    .await?;

    let status = build_status(&state, auth.member_id, Some(&saved)).await?;
    Ok(axum::Json(SwileSyncResponse {
        imported,
        skipped_duplicates: skipped,
        total_parsed: i64::try_from(parsed.operations.len()).unwrap_or(0),
        status,
    }))
}

async fn disconnect(
    State(state): State<AppState>,
    auth: Auth,
    Query(query): Query<DisconnectQuery>,
) -> AppResult<StatusCode> {
    let now = state.clock.now();
    let row = find_connection(&state, auth.member_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Swile connection not found".into()))?;

    db::query("DELETE FROM swile_connection WHERE id = $1 AND member_id = $2")
        .bind(row.id)
        .bind(auth.member_id)
        .execute(&state.db)
        .await?;

    if query.delete_account
        && let Some(acct_id) = row.account_id
    {
        db::query(
            "UPDATE account SET deleted_at = $3, updated_at = $3 \
             WHERE id = $1 AND member_id = $2 AND deleted_at IS NULL",
        )
        .bind(acct_id)
        .bind(auth.member_id)
        .bind(now)
        .execute(&state.db)
        .await?;
    }

    Ok(StatusCode::NO_CONTENT)
}

/// MemberSync hook: syncs a member's Swile connection when a token is stored; otherwise skips cleanly.
pub async fn resync_reporting(state: &AppState, member_id: i64) -> SourceSyncResult {
    let report = |status, message: String| SourceSyncResult {
        source: SOURCE.to_owned(),
        status,
        message,
    };
    let row = match find_connection(state, member_id).await {
        Ok(Some(row)) => row,
        Ok(None) => {
            return report(
                SyncStatus::SkippedNotConnected,
                "No Swile connection configured".to_owned(),
            );
        }
        Err(e) => {
            tracing::error!("Swile lookup failed for member {member_id}: {e}");
            return report(
                SyncStatus::Failed,
                "Failed to load Swile connection".to_owned(),
            );
        }
    };
    if row.encrypted_session.as_deref().is_none_or(str::is_empty) {
        return report(
            SyncStatus::SkippedNotConnected,
            "Swile connection uses manual import".to_owned(),
        );
    }
    match sync_stored(state, member_id, row).await {
        Ok(done) => report(
            SyncStatus::Synced,
            format!("Synced Swile ({} new operations)", done.imported),
        ),
        Err(e) => {
            tracing::warn!("Swile sync failed for member {member_id}: {e}");
            let message = match e {
                AppError::BadRequest(m) | AppError::Status { detail: m, .. } => m,
                _ => "Swile sync failed".to_owned(),
            };
            report(SyncStatus::Failed, message)
        }
    }
}
