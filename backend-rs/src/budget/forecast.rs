//! The projected balance of the current accounts, calendar month by calendar month: recurring
//! series on their due dates, everything else at its average.

use std::collections::HashMap;

use axum::extract::State;
use chrono::{Datelike, Months, NaiveDate};
use rust_decimal::Decimal;
use serde::Serialize;

use super::history::History;
use super::lens::{self, Lens, Scope};
use super::params::Params;
use super::recurring;
use super::{allocation, jdec};
use crate::AppState;
use crate::auth::Auth;
use crate::error::{AppError, AppResult};
use crate::ledger::decimal::{HALF_UP, divide};
use crate::ledger::model::AssetClass;
use crate::routes::Routes;

const DEFAULT_MONTHS: u32 = 12;
const MAX_MONTHS: u32 = 24;
/// Complete pay cycles behind each average.
const AVERAGE_MONTHS: usize = 3;

pub fn register(routes: &mut Routes) {
    routes.get("/api/budget/forecast", forecast);
}

/// A quarterly or yearly expense, as a positive amount.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DueItem {
    pub label: String,
    #[serde(with = "jdec")]
    pub amount: Decimal,
    pub due_date: NaiveDate,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForecastMonth {
    /// First day of the calendar month. The month under way counts from today.
    pub month: NaiveDate,
    #[serde(with = "jdec")]
    pub projected_income: Decimal,
    #[serde(with = "jdec")]
    pub projected_fixed_expenses: Decimal,
    #[serde(with = "jdec")]
    pub projected_variable_expenses: Decimal,
    #[serde(with = "jdec")]
    pub projected_net: Decimal,
    #[serde(with = "jdec")]
    pub projected_ending_balance: Decimal,
    /// Largest first.
    pub due_items: Vec<DueItem>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForecastResponse {
    #[serde(with = "jdec")]
    pub starting_balance: Decimal,
    /// The monthly average, whether the projection includes it or not.
    #[serde(with = "jdec")]
    pub average_variable_expenses: Decimal,
    /// The complete cycles really averaged.
    pub months_covered: usize,
    pub months: Vec<ForecastMonth>,
}

fn month_start(date: NaiveDate) -> NaiveDate {
    date.with_day(1).unwrap_or(date)
}

fn plus_months(date: NaiveDate, months: u32) -> NaiveDate {
    date.checked_add_months(Months::new(months))
        .unwrap_or(NaiveDate::MAX)
}

struct Averages {
    income: Decimal,
    variable: Decimal,
    months_covered: usize,
}

/// What the recurring series do not explain, per month.
async fn averages(
    state: &AppState,
    member_id: i64,
    lens: Lens,
    paid_by: &HashMap<i64, i64>,
) -> AppResult<Averages> {
    // What a Tricount partner paid left none of these accounts.
    let co_payer = lens::co_payer_accounts(&state.db, member_id).await?;
    let history = History::load(state, member_id, lens, AVERAGE_MONTHS).await?;
    let rest = history.over(AVERAGE_MONTHS, |tx| {
        !co_payer.contains(&tx.account_id) && !paid_by.contains_key(&tx.id)
    });
    let mut income = rest.income();
    if lens.scope == Scope::Joint {
        // The partners fund the pot by transfer: that is its income.
        let current = |id: i64| {
            !co_payer.contains(&id)
                && history
                    .refs()
                    .accounts
                    .get(&id)
                    .is_some_and(|a| AssetClass::of(a.account_type) == AssetClass::Current)
        };
        let funded = history.transferred(AVERAGE_MONTHS, |tx| current(tx.account_id));
        income += rest.average(funded).max(Decimal::ZERO);
    }
    Ok(Averages {
        income,
        variable: rest.expense(),
        months_covered: rest.months,
    })
}

pub async fn compute(
    state: &AppState,
    member_id: i64,
    lens: Lens,
    months: u32,
    include_variable: bool,
) -> AppResult<ForecastResponse> {
    let today = state.clock.today();
    let first = month_start(today);
    let end = plus_months(first, months).pred_opt().unwrap_or(today);
    let starting_balance = allocation::liquid_balance(state, member_id, lens).await?;
    let active = recurring::active(state, member_id, lens).await?;
    let average = averages(state, member_id, lens, &active.paid_by).await?;

    let horizon = i32::try_from((end - today).num_days()).unwrap_or(i32::MAX);
    let mut due: Vec<(NaiveDate, i64, String, Decimal)> =
        recurring::upcoming(state, member_id, lens, today, horizon)
            .await?
            .into_iter()
            .map(|o| (o.due_date, o.series_id, o.label, o.expected_amount))
            .collect();
    due.extend(
        recurring::overdue(&active.series, first, today)
            .map(|s| (today, s.id, s.label.clone(), s.expected_amount)),
    );
    let spread: Vec<i64> = active
        .series
        .iter()
        .filter(|s| recurring::monthly_provision(s.cadence, s.expected_amount).is_some())
        .map(|s| s.id)
        .collect();
    let recurring_income = active
        .series
        .iter()
        .any(|s| s.expected_amount > Decimal::ZERO && s.next_due_date.is_some());

    let mut balance = starting_balance;
    let mut out = Vec::new();
    for index in 0..months {
        let month = plus_months(first, index);
        let next = plus_months(first, index + 1);
        let days = (next - month).num_days();
        let left = (next - month.max(today)).num_days();
        // Only what is left of the month under way.
        let part = |monthly: Decimal| {
            if left == days {
                return monthly;
            }
            divide(
                monthly * Decimal::from(left),
                Decimal::from(days),
                2,
                HALF_UP,
            )
        };
        let items: Vec<_> = due
            .iter()
            .filter(|(date, ..)| *date >= month && *date < next)
            .collect();
        let income = if recurring_income {
            items.iter().map(|i| i.3.max(Decimal::ZERO)).sum()
        } else {
            part(average.income)
        };
        let fixed: Decimal = items
            .iter()
            .map(|i| jdec::negate(i.3).max(Decimal::ZERO))
            .sum();
        let variable = if include_variable {
            part(average.variable)
        } else {
            Decimal::ZERO
        };
        let net = income - fixed - variable;
        balance += net;
        let mut due_items: Vec<DueItem> = items
            .iter()
            .filter(|(_, id, _, amount)| *amount < Decimal::ZERO && spread.contains(id))
            .map(|(date, _, label, amount)| DueItem {
                label: label.clone(),
                amount: jdec::negate(*amount),
                due_date: *date,
            })
            .collect();
        due_items.sort_by_key(|item| std::cmp::Reverse(item.amount));
        out.push(ForecastMonth {
            month,
            projected_income: income,
            projected_fixed_expenses: fixed,
            projected_variable_expenses: variable,
            projected_net: net,
            projected_ending_balance: balance,
            due_items,
        });
    }
    Ok(ForecastResponse {
        starting_balance,
        average_variable_expenses: average.variable,
        months_covered: average.months_covered,
        months: out,
    })
}

async fn forecast(
    State(state): State<AppState>,
    auth: Auth,
    params: Params,
) -> AppResult<axum::Json<ForecastResponse>> {
    let months = params.or_default("months", DEFAULT_MONTHS)?;
    if !(1..=MAX_MONTHS).contains(&months) {
        return Err(AppError::BadRequest(format!(
            "months must be between 1 and {MAX_MONTHS}"
        )));
    }
    let include_variable = params.or_default("include_variable", true)?;
    Ok(axum::Json(
        compute(
            &state,
            auth.member_id,
            params.lens()?,
            months,
            include_variable,
        )
        .await?,
    ))
}
