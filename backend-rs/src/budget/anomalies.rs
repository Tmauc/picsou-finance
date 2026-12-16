//! The charges worth a second look: the same amount taken twice within a few days, and a purchase
//! far above what its category usually costs. Nothing is stored but what the member dismissed.

use std::collections::{HashMap, HashSet};

use axum::extract::State;
use axum::http::StatusCode;
use chrono::{Days, Months, NaiveDate};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::detection::median_amount;
use super::lens::{Lens, Perimeter};
use super::params::Params;
use super::repo::{self, Refs};
use super::{categorization, jdec};
use crate::AppState;
use crate::auth::Auth;
use crate::error::{AppError, AppResult};
use crate::http::json::{Errors, Json, Validate};
use crate::ledger::access;
use crate::ledger::decimal::{HALF_UP, set_scale};
use crate::ledger::manual_transactions::TransactionResponse;
use crate::ledger::model::{CategoryKind, Transaction};
use crate::ledger::transactions;
use crate::routes::Routes;

/// How far back a charge is still worth a check. The medians read twelve months.
const REVIEW_DAYS: u64 = 90;
const BASELINE_MONTHS: u32 = 12;
/// Two charges this close may be one taken twice.
const DUPLICATE_DAYS: i64 = 3;
const DUPLICATE_GAP: Decimal = Decimal::from_parts(5, 0, 0, false, 2);
const OUTLIER_MIN_AMOUNT: Decimal = Decimal::from_parts(50, 0, 0, false, 0);
/// 2.5 times the median of the category.
const OUTLIER_RATIO: Decimal = Decimal::from_parts(25, 0, 0, false, 1);
/// Fewer expenses than this say nothing about what a category usually costs.
const OUTLIER_MIN_EXPENSES: usize = 4;

pub fn register(routes: &mut Routes) {
    routes
        .get("/api/budget/anomalies", anomalies)
        .post("/api/budget/anomalies/dismiss", dismiss);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AnomalyKind {
    Duplicate,
    Outlier,
}

impl AnomalyKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Duplicate => "DUPLICATE",
            Self::Outlier => "OUTLIER",
        }
    }
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnomalyResponse {
    pub kind: AnomalyKind,
    /// What [`dismiss`] takes back: the ids of the transactions, so a new charge is a new anomaly.
    pub fingerprint: String,
    pub transaction: TransactionResponse,
    /// The earlier charge a duplicate repeats.
    pub duplicate_of: Option<TransactionResponse>,
    /// What an outlier's category usually costs, over twelve months.
    #[serde(with = "jdec::option")]
    pub category_median: Option<Decimal>,
}

/// A row with what the bank booked, in euros.
struct Charge<'a> {
    tx: &'a Transaction,
    amount: Decimal,
}

/// Each charge with the nearest earlier one it repeats, rows being in date order.
fn duplicates<'a>(charges: &'a [Charge<'a>]) -> Vec<(&'a Charge<'a>, &'a Charge<'a>)> {
    charges
        .iter()
        .enumerate()
        .filter_map(|(i, charge)| {
            let earlier = charges[..i]
                .iter()
                .rev()
                .take_while(|e| (charge.tx.date - e.tx.date).num_days() <= DUPLICATE_DAYS)
                .find(|e| {
                    e.tx.account_id == charge.tx.account_id
                        && !charge.amount.is_zero()
                        && (e.amount > Decimal::ZERO) == (charge.amount > Decimal::ZERO)
                        && (e.amount - charge.amount).abs() <= DUPLICATE_GAP
                })?;
            Some((charge, earlier))
        })
        .collect()
}

/// The expenses far above the median of their category, with that median.
fn outliers<'a>(charges: &'a [Charge<'a>], refs: &Refs) -> Vec<(&'a Charge<'a>, Decimal)> {
    let mut by_category: HashMap<i64, Vec<&Charge>> = HashMap::new();
    for charge in charges.iter().filter(|c| c.amount < Decimal::ZERO) {
        if let Some(category) = refs.category(charge.tx) {
            by_category.entry(category.id).or_default().push(charge);
        }
    }
    by_category
        .into_values()
        .filter(|expenses| expenses.len() >= OUTLIER_MIN_EXPENSES)
        .flat_map(|expenses| {
            let amounts: Vec<Decimal> = expenses.iter().map(|c| c.amount.abs()).collect();
            let median = set_scale(median_amount(&amounts), 2, HALF_UP);
            expenses
                .into_iter()
                .filter(move |c| {
                    let spent = c.amount.abs();
                    spent >= OUTLIER_MIN_AMOUNT && spent > median * OUTLIER_RATIO
                })
                .map(move |c| (c, median))
        })
        .collect()
}

async fn dismissed(state: &AppState, member_id: i64) -> sqlx::Result<HashSet<(String, String)>> {
    let rows: Vec<(String, String)> = crate::db::query_as(
        "SELECT kind, fingerprint FROM budget_anomaly_dismissal WHERE member_id = $1",
    )
    .bind(member_id)
    .fetch_all(&state.db)
    .await?;
    Ok(rows.into_iter().collect())
}

/// The anomalies of the last [`REVIEW_DAYS`] the member has not dismissed, newest first.
pub async fn list_for(
    state: &AppState,
    member_id: i64,
    lens: Lens,
) -> AppResult<Vec<AnomalyResponse>> {
    let today = state.clock.today();
    let from = today
        .checked_sub_months(Months::new(BASELINE_MONTHS))
        .unwrap_or(NaiveDate::MIN);
    let since = today
        .checked_sub_days(Days::new(REVIEW_DAYS))
        .unwrap_or(NaiveDate::MIN);
    let perimeter = Perimeter::load(&state.db, member_id, lens).await?;
    // Whole rows are shown here, and those of a co-owned investment stay its owner's.
    let account_ids: Vec<i64> = perimeter
        .accounts
        .iter()
        .filter(|a| a.member_id == member_id || access::is_bank_account(a))
        .map(|a| a.id)
        .collect();
    let bridge = perimeter.categories(state, member_id).await?;
    let mut rows = repo::accounts_between(&state.db, &account_ids, from, today).await?;
    for row in &mut rows {
        row.category_id = row.category_id.map(|id| bridge.own(id));
    }
    let refs = Refs::load(&state.db, &rows).await?;
    rows.retain(|tx| {
        refs.category(tx)
            .is_none_or(|c| c.kind != CategoryKind::Transfer)
    });
    let mut charges = Vec::with_capacity(rows.len());
    for tx in &rows {
        let prices = &*state.ledger.prices;
        let amount = repo::amount_in_eur(prices, today, tx.amount, &tx.native_currency).await;
        charges.push(Charge { tx, amount });
    }

    let kb = state.ledger.knowledge_base(&state.db).await?;
    let shown = |tx: &Transaction| refs.response(tx).map(|r| r.with_resolved_brand(&kb));
    let repeated = duplicates(&charges)
        .into_iter()
        .filter_map(|(charge, earlier)| {
            Some(AnomalyResponse {
                kind: AnomalyKind::Duplicate,
                fingerprint: duplicate_fingerprint(charge.tx.id, earlier.tx.id),
                transaction: shown(charge.tx)?,
                duplicate_of: Some(shown(earlier.tx)?),
                category_median: None,
            })
        });
    let unusual = outliers(&charges, &refs)
        .into_iter()
        .filter_map(|(charge, median)| {
            Some(AnomalyResponse {
                kind: AnomalyKind::Outlier,
                fingerprint: charge.tx.id.to_string(),
                transaction: shown(charge.tx)?,
                duplicate_of: None,
                category_median: Some(median),
            })
        });
    let dismissed = dismissed(state, member_id).await?;
    let mut found: Vec<AnomalyResponse> = repeated
        .chain(unusual)
        .filter(|a| a.transaction.date >= since)
        .filter(|a| !dismissed.contains(&(a.kind.as_str().to_owned(), a.fingerprint.clone())))
        .collect();
    found.sort_by_key(|a| {
        (
            std::cmp::Reverse((a.transaction.date, a.transaction.id)),
            a.kind.as_str(),
        )
    });
    Ok(found)
}

async fn anomalies(
    State(state): State<AppState>,
    auth: Auth,
    params: Params,
) -> AppResult<axum::Json<Vec<AnomalyResponse>>> {
    Ok(axum::Json(
        list_for(&state, auth.member_id, params.lens()?).await?,
    ))
}

fn duplicate_fingerprint(a: i64, b: i64) -> String {
    format!("{}-{}", a.min(b), a.max(b))
}

#[derive(Debug, Clone, Deserialize)]
pub struct DismissRequest {
    pub kind: AnomalyKind,
    pub fingerprint: String,
}

impl DismissRequest {
    /// The transactions it names, None when the list never gave such a fingerprint.
    fn transaction_ids(&self) -> Option<Vec<i64>> {
        let ids: Vec<i64> = self
            .fingerprint
            .split('-')
            .map(|id| id.parse().ok())
            .collect::<Option<_>>()?;
        let canonical = match (self.kind, ids.as_slice()) {
            (AnomalyKind::Duplicate, [a, b]) if a != b => duplicate_fingerprint(*a, *b),
            (AnomalyKind::Outlier, [id]) => id.to_string(),
            _ => return None,
        };
        (canonical == self.fingerprint).then_some(ids)
    }
}

impl Validate for DismissRequest {
    fn validate(&self, errors: &mut Errors) {
        if self.transaction_ids().is_none() {
            let message = errors.default_message("must be valid", "doit être valide");
            errors.add("fingerprint", message);
        }
    }
}

/// Marks an anomaly as legitimate for this member. Dismissing it again changes nothing.
async fn dismiss(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<DismissRequest>,
) -> AppResult<StatusCode> {
    let ids = req.transaction_ids().unwrap_or_default();
    let mut conn = state.db.begin().await?;
    let accounts = transactions::accounts_of(&mut conn, &ids).await?;
    if accounts.len() != ids.len() {
        return Err(categorization::transaction_not_found());
    }
    for account_id in accounts {
        access::require_readable_transactions(
            &mut crate::db::AsDbHandle::as_handle(&mut conn),
            account_id,
            auth.member_id,
        )
        .await
        .map_err(|e| match e {
            AppError::NotFound(_) => categorization::transaction_not_found(),
            other => other,
        })?;
    }
    crate::db::query(
        "INSERT INTO budget_anomaly_dismissal (member_id, kind, fingerprint, created_at) \
         VALUES ($1, $2, $3, $4) ON CONFLICT (member_id, kind, fingerprint) DO NOTHING",
    )
    .bind(auth.member_id)
    .bind(req.kind.as_str())
    .bind(&req.fingerprint)
    .bind(state.clock.now())
    .execute(&mut conn)
    .await?;
    conn.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
