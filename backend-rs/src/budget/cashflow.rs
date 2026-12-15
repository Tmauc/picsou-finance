//! CashflowService: income, expense and net over the current cycle or the year to date, split by
//! sign (uncategorized rows count) and bucketed per pay cycle, transfers left out.

use axum::extract::State;
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::Serialize;

use super::cycle::{self, CashflowPeriod, CycleRange};
use super::params::Params;
use super::repo::{self, Selection};
use super::{jdec, settings};
use crate::AppState;
use crate::auth::Auth;
use crate::error::AppResult;
use crate::routes::Routes;

pub fn register(routes: &mut Routes) {
    routes.get("/api/cashflow", cashflow);
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CashflowBucket {
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub label: String,
    #[serde(with = "jdec")]
    pub income: Decimal,
    #[serde(with = "jdec")]
    pub expense: Decimal,
    #[serde(with = "jdec")]
    pub net: Decimal,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CashflowResponse {
    pub period: CashflowPeriod,
    pub from: NaiveDate,
    pub to: NaiveDate,
    #[serde(with = "jdec")]
    pub income: Decimal,
    #[serde(with = "jdec")]
    pub expense: Decimal,
    #[serde(with = "jdec")]
    pub net: Decimal,
    pub series: Vec<CashflowBucket>,
}

struct Accumulator {
    cycle: CycleRange,
    income: Decimal,
    expense: Decimal,
}

pub async fn compute(
    state: &AppState,
    member_id: i64,
    period: CashflowPeriod,
    today: NaiveDate,
) -> AppResult<CashflowResponse> {
    let req = super::params::PeriodRequest {
        period,
        anchor: today,
        from: None,
        to: None,
    };
    compute_request(state, member_id, req).await
}

pub async fn compute_request(
    state: &AppState,
    member_id: i64,
    req: super::params::PeriodRequest,
) -> AppResult<CashflowResponse> {
    let day = settings::cycle_start_day(&state.db, member_id).await?;
    let (period, from, to) = repo::resolve_period(&state.db, member_id, req, day).await?;
    let (rows, refs) = repo::movements(state, member_id, from, to, Selection::All).await?;
    let mut buckets: Vec<Accumulator> =
        if period == CashflowPeriod::All && rows.is_empty() && from == cycle::epoch_fallback() {
            Vec::new()
        } else {
            cycle::cycles_between(from, to, day)
                .into_iter()
                .map(|cycle| Accumulator {
                    cycle,
                    income: Decimal::ZERO,
                    expense: Decimal::ZERO,
                })
                .collect()
        };
    for tx in rows
        .iter()
        .filter(|tx| refs.accounts.contains_key(&tx.account_id) && !tx.is_transfer(&refs))
    {
        let cycle = cycle::cycle_for(tx.date, day);
        let index = match buckets.iter().position(|b| b.cycle.start == cycle.start) {
            Some(i) => i,
            None => {
                buckets.push(Accumulator {
                    cycle,
                    income: Decimal::ZERO,
                    expense: Decimal::ZERO,
                });
                buckets.len() - 1
            }
        };
        let bucket = &mut buckets[index];
        if tx.amount.is_sign_negative() && !tx.amount.is_zero() {
            bucket.expense += jdec::negate(tx.amount);
        } else {
            bucket.income += tx.amount;
        }
    }
    let mut income = Decimal::ZERO;
    let mut expense = Decimal::ZERO;
    let series = buckets
        .iter()
        .map(|b| {
            income += b.income;
            expense += b.expense;
            CashflowBucket {
                start: b.cycle.start,
                end: b.cycle.end,
                label: b.cycle.start.format("%Y-%m").to_string(),
                income: b.income,
                expense: b.expense,
                net: b.income - b.expense,
            }
        })
        .collect();
    Ok(CashflowResponse {
        period,
        from,
        to,
        income,
        expense,
        net: income - expense,
        series,
    })
}

async fn cashflow(
    State(state): State<AppState>,
    auth: Auth,
    params: Params,
) -> AppResult<axum::Json<CashflowResponse>> {
    let req = params.period_request(state.clock.today())?;
    Ok(axum::Json(
        compute_request(&state, auth.member_id, req).await?,
    ))
}
