//! TransactionCategorizationController: the cross-account transaction search, the "to
//! categorize" inbox, manual categorization (optionally learning a rule and applying it to
//! matching rows) and the AI categorization job.

use std::collections::HashMap;

use axum::extract::State;
use axum::http::StatusCode;
use serde::Deserialize;

use super::ai_job;
use super::categories::require;
use super::params::Params;
use super::repo::{self, Refs};
use super::rules::{NewRule, insert_rule, rule_matches};
use crate::AppState;
use crate::auth::Auth;
use crate::db::{AsDbHandle, DbFromRow, DbHandle};
use crate::error::{AppError, AppResult};
use crate::http::json::{Errors, Json, Path, Validate};
use crate::ledger::manual_transactions::{PeerLoanLink, PeerLoanLinkKind, TransactionResponse};
use crate::ledger::model::{CategorizationRule, RuleMatchType, RuleSource};
use crate::ledger::sync_values::{java_is_blank, java_trim};
use crate::ledger::transactions;
use crate::routes::Routes;

pub fn register(routes: &mut Routes) {
    routes
        .get("/api/transactions", search)
        .get("/api/transactions/uncategorized", uncategorized)
        .patch("/api/transactions/{id}", patch_transaction)
        .put("/api/transactions/{id}/category", categorize)
        .post("/api/transactions/categorize-ai", ai_job::start_handler)
        .get(
            "/api/transactions/categorize-ai/status",
            ai_job::status_handler,
        );
}

#[derive(DbFromRow)]
struct LinkRow {
    transaction_id: i64,
    account_id: i64,
    account_name: String,
}

/// PeerLoanTransactionLinks.linksFor: the lending outflow that funded a loan, or a repayment
/// linked from an existing row; the lending link wins when a row is both.
async fn peer_loan_links(state: &AppState, ids: &[i64]) -> AppResult<HashMap<i64, PeerLoanLink>> {
    let mut links = HashMap::new();
    if ids.is_empty() {
        return Ok(links);
    }
    let lending: Vec<LinkRow> = crate::db::query_as::<LinkRow>(
        "SELECT t.lending_transaction_id AS transaction_id, a.id AS account_id, a.name AS account_name \
         FROM peer_loan_terms t JOIN account a ON a.id = t.account_id AND a.deleted_at IS NULL \
         WHERE t.lending_transaction_id = ANY($1) ORDER BY t.id",
    )
    .bind(ids)
    .fetch_all(&state.db)
    .await?;
    let repayments: Vec<LinkRow> = crate::db::query_as::<LinkRow>(
        "SELECT r.cash_transaction_id AS transaction_id, a.id AS account_id, a.name AS account_name \
         FROM peer_loan_repayment r JOIN account a ON a.id = r.account_id AND a.deleted_at IS NULL \
         WHERE r.cash_transaction_id = ANY($1) ORDER BY r.id",
    )
    .bind(ids)
    .fetch_all(&state.db)
    .await?;
    let tagged = lending
        .into_iter()
        .map(|r| (r, PeerLoanLinkKind::Lending))
        .chain(
            repayments
                .into_iter()
                .map(|r| (r, PeerLoanLinkKind::Repayment)),
        );
    for (row, kind) in tagged {
        links.entry(row.transaction_id).or_insert(PeerLoanLink {
            kind,
            account_id: Some(row.account_id),
            account_name: Some(row.account_name),
        });
    }
    Ok(links)
}

async fn search(
    State(state): State<AppState>,
    auth: Auth,
    params: Params,
) -> AppResult<axum::Json<Vec<TransactionResponse>>> {
    let period: Option<super::cycle::CashflowPeriod> = params.optional("period")?;
    let (from, to) = if period == Some(super::cycle::CashflowPeriod::All)
        && params.date("from")?.is_none()
        && params.date("to")?.is_none()
    {
        let earliest = repo::earliest_transaction_date(
            &state.db,
            auth.member_id,
            super::lens::Lens::default(),
        )
        .await?;
        super::cycle::all_time_range(earliest, state.clock.today())
    } else {
        let from = params.required_date("from")?;
        let to = params.required_date("to")?;
        if from > to {
            return Err(AppError::BadRequest(
                "'from' must be on or before 'to'".to_owned(),
            ));
        }
        (from, to)
    };
    let account_id = params.optional::<i64>("accountId")?;
    let category_id = params.optional::<i64>("categoryId")?;
    let rows = repo::search(&state.db, auth.member_id, from, to, account_id, category_id).await?;
    let refs = Refs::load(&state.db, &rows).await?;
    let accounts: Vec<_> = refs.accounts.values().cloned().collect();
    let shares = crate::ledger::access::shares_for(&state.db, &accounts, auth.member_id).await?;
    let kb = state.ledger.knowledge_base(&state.db).await?;
    let ids: Vec<i64> = rows.iter().map(|t| t.id).collect();
    let mut links = peer_loan_links(&state, &ids).await?;
    let co_payer_origins = repo::co_payer_origins(
        &state.db,
        &*state.ledger.prices,
        state.clock.today(),
        auth.member_id,
        &ids,
    )
    .await?;
    Ok(axum::Json(
        rows.iter()
            .filter_map(|tx| {
                let account_share = shares
                    .get(&tx.account_id)
                    .copied()
                    .unwrap_or(rust_decimal::Decimal::ONE_HUNDRED);
                let share = repo::effective_share(tx.personal_share_percent, account_share);
                let mut response = refs
                    .response(tx)?
                    .with_resolved_brand(&kb)
                    .with_effective_share(share);
                if let Some(origin) = co_payer_origins.get(&tx.id) {
                    response = origin.apply(response);
                }
                response.peer_loan_link = links.remove(&tx.id);
                Some(response)
            })
            .collect(),
    ))
}

pub async fn uncategorized(
    State(state): State<AppState>,
    auth: Auth,
) -> AppResult<axum::Json<Vec<TransactionResponse>>> {
    let rows = repo::uncategorized(&state.db, auth.member_id).await?;
    let refs = Refs::load(&state.db, &rows).await?;
    let kb = state.ledger.knowledge_base(&state.db).await?;
    Ok(axum::Json(
        rows.iter()
            .filter_map(|tx| refs.response(tx).map(|r| r.with_resolved_brand(&kb)))
            .collect(),
    ))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategorizeRequest {
    category_id: Option<i64>,
    #[serde(default, deserialize_with = "crate::http::json::null_as_false")]
    create_rule: bool,
    rule_pattern: Option<String>,
    rule_match_type: Option<RuleMatchType>,
    apply_to_transaction_ids: Option<Vec<Option<i64>>>,
}

impl Validate for CategorizeRequest {
    fn validate(&self, errors: &mut Errors) {
        errors.not_null("categoryId", self.category_id.as_ref());
    }
}

pub(super) fn transaction_not_found() -> AppError {
    AppError::NotFound("Transaction not found".into())
}

/// learnRuleInternal: the member's rule for (matchType, pattern), compared without case, or a
/// new AUTO rule. An existing rule keeps its own category.
async fn learn_rule(
    conn: &mut DbHandle<'_>,
    state: &AppState,
    pattern: &str,
    match_type: RuleMatchType,
    category_id: i64,
    member_id: i64,
) -> AppResult<CategorizationRule> {
    // Compared in Rust: SQLite's upper() folds ASCII only, and PostgreSQL's follows the locale
    // of the cluster, so "Épicerie" and "épicerie" would each get their own rule.
    let wanted = pattern.to_lowercase();
    let existing = crate::db::query_as::<CategorizationRule>(
        "SELECT id, member_id, match_type, pattern, category_id, priority, source, created_at \
         FROM categorization_rule WHERE member_id = $1 AND match_type = $2 ORDER BY id",
    )
    .bind(member_id)
    .bind(match_type)
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .find(|rule| rule.pattern.to_lowercase() == wanted);
    if let Some(rule) = existing {
        return Ok(rule);
    }
    let category = require(&mut *conn, category_id, member_id).await?;
    let new = NewRule {
        member_id,
        match_type,
        pattern,
        category_id: category.id,
        priority: 0,
        source: RuleSource::Auto,
    };
    Ok(insert_rule(&mut *conn, &new, state.clock.now()).await?)
}

/// retroApply: the rule's category on matching rows that were not categorized by hand. Without
/// explicit ids only uncategorized rows are considered; explicit ids may be re-categorized.
async fn retro_apply(
    conn: &mut DbHandle<'_>,
    rule: &CategorizationRule,
    explicit_ids: &[i64],
    member_id: i64,
) -> AppResult<()> {
    let cherry_pick = !explicit_ids.is_empty();
    let candidates = if cherry_pick {
        repo::member_rows_by_ids(&mut *conn, explicit_ids, member_id).await?
    } else {
        repo::uncategorized(&mut *conn, member_id).await?
    };
    for mut tx in candidates {
        if tx.category_manual || (tx.category_id.is_some() && !cherry_pick) {
            continue;
        }
        if rule_matches(rule, &tx) {
            tx.category_id = Some(rule.category_id);
            repo::save_categorization(&mut *conn, &tx).await?;
        }
    }
    Ok(())
}

pub async fn categorize(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(req): Json<CategorizeRequest>,
) -> AppResult<StatusCode> {
    let member_id = auth.member_id;
    let mut conn = state.db.begin().await?;
    let mut tx = transactions::find_by_id_and_member(&mut conn, id, member_id)
        .await?
        .ok_or_else(transaction_not_found)?;
    let category = require(&mut conn, req.category_id.unwrap_or_default(), member_id).await?;
    let previous = tx.category_id.map(|previous| (tx.id, previous));
    tx.category_id = Some(category.id);
    tx.category_manual = true;
    repo::save_categorization(&mut conn, &tx).await?;
    if req.create_rule {
        let explicit = req
            .rule_pattern
            .as_deref()
            .filter(|p| !java_is_blank(p))
            .zip(req.rule_match_type);
        let learned = match explicit {
            Some((pattern, match_type)) => Some((java_trim(pattern).to_owned(), match_type)),
            None => tx
                .counterparty
                .as_deref()
                .filter(|c| !java_is_blank(c))
                .map(|c| (java_trim(c).to_owned(), RuleMatchType::Counterparty)),
        };
        if let Some((pattern, match_type)) = learned {
            let mut handle = conn.as_handle();
            let rule = learn_rule(
                &mut handle,
                &state,
                &pattern,
                match_type,
                category.id,
                member_id,
            )
            .await?;
            let ids: Vec<i64> = req
                .apply_to_transaction_ids
                .iter()
                .flatten()
                .flatten()
                .copied()
                .collect();
            retro_apply(&mut handle, &rule, &ids, member_id).await?;
        }
    }
    conn.commit().await?;
    // A withdrawal given an expense category leaves the cash wallet, and comes back as a transfer.
    crate::connectors::tricount::cash::reconcile_recategorized(&state, member_id, previous).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchTransactionRequest {
    /// Absent, the share stays; null gives it back to the account's split.
    #[serde(default, with = "serde_with::rust::double_option")]
    pub personal_share_percent: Option<Option<rust_decimal::Decimal>>,
    /// Absent, the flag stays.
    pub is_exceptional: Option<bool>,
}

impl Validate for PatchTransactionRequest {
    fn validate(&self, errors: &mut Errors) {
        if let Some(Some(share)) = self.personal_share_percent
            && (share < rust_decimal::Decimal::ZERO || share > rust_decimal::Decimal::ONE_HUNDRED)
        {
            let message = errors.default_message(
                "must be between 0 and 100",
                "doit être compris entre 0 et 100",
            );
            errors.add("personalSharePercent", message);
        }
    }
}

pub async fn patch_transaction(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(req): Json<PatchTransactionRequest>,
) -> AppResult<axum::Json<TransactionResponse>> {
    let member_id = auth.member_id;
    let mut conn = state.db.begin().await?;
    let mut tx = transactions::find_by_id_and_member(&mut conn, id, member_id)
        .await?
        .ok_or_else(transaction_not_found)?;
    if req.personal_share_percent.is_some() {
        let (_, withdrawn) =
            crate::connectors::tricount::cash::converted(&mut conn.as_handle(), member_id).await?;
        if withdrawn.contains(&tx.id) {
            return Err(AppError::coded(
                axum::http::StatusCode::BAD_REQUEST,
                "CASH_WITHDRAWAL_SHARE",
                "This withdrawal is in the cash wallet: set the share on the wallet's lines",
            ));
        }
    }
    if let Some(share) = req.personal_share_percent {
        tx.personal_share_percent = share.map(|p| {
            crate::ledger::decimal::set_scale(p, 4, crate::ledger::decimal::HALF_UP).normalize()
        });
        tx.personal_share_manual = share.is_some();
    }
    if let Some(exceptional) = req.is_exceptional {
        if exceptional && tx.amount <= rust_decimal::Decimal::ZERO {
            return Err(AppError::BadRequest(
                "Only an income can be exceptional".to_owned(),
            ));
        }
        tx.is_exceptional = exceptional;
    }
    crate::db::query(
        "UPDATE \"transaction\" SET personal_share_percent = $2, personal_share_manual = $3, \
         is_exceptional = $4 WHERE id = $1",
    )
    .bind(tx.id)
    .bind(tx.personal_share_percent)
    .bind(tx.personal_share_manual)
    .bind(tx.is_exceptional)
    .execute(&mut conn)
    .await?;
    conn.commit().await?;

    let refs = Refs::load(&state.db, std::slice::from_ref(&tx)).await?;
    let accounts: Vec<_> = refs.accounts.values().cloned().collect();
    let shares = crate::ledger::access::shares_for(&state.db, &accounts, member_id).await?;
    let account_share = shares
        .get(&tx.account_id)
        .copied()
        .unwrap_or(rust_decimal::Decimal::ONE_HUNDRED);
    let share = repo::effective_share(tx.personal_share_percent, account_share);
    let kb = state.ledger.knowledge_base(&state.db).await?;
    let mut links = peer_loan_links(&state, &[tx.id]).await?;
    let co_payer_origins = repo::co_payer_origins(
        &state.db,
        &*state.ledger.prices,
        state.clock.today(),
        member_id,
        &[tx.id],
    )
    .await?;
    let mut response = refs
        .response(&tx)
        .ok_or_else(transaction_not_found)?
        .with_resolved_brand(&kb)
        .with_effective_share(share);
    if let Some(origin) = co_payer_origins.get(&tx.id) {
        response = origin.apply(response);
    }
    response.peer_loan_link = links.remove(&tx.id);
    Ok(axum::Json(response))
}
