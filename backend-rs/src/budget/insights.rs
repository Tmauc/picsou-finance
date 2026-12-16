//! The overview's insights: what is left to spend before the next cycle, the savings rate with and
//! without the loan principal paid back, and where the money goes merchant by merchant.

use std::collections::HashMap;

use axum::extract::State;
use chrono::{Days, NaiveDate};
use rust_decimal::Decimal;
use serde::Serialize;

use super::cycle::{self, CashflowPeriod, CycleRange};
use super::flow::Sides;
use super::lens::{Lens, Perimeter};
use super::params::{Params, PeriodRequest};
use super::recurring::{self, resolve_brand};
use super::repo::{self, Movement, Refs, Selection};
use super::{allocation, jdec, settings};
use crate::AppState;
use crate::auth::Auth;
use crate::db::DbFromRow;
use crate::error::AppResult;
use crate::ledger::decimal::{HALF_UP, divide};
use crate::ledger::model::{AccountType, AssetClass};
use crate::ledger::{liabilities, loans, merchants};
use crate::routes::Routes;

const TOP_MERCHANTS: usize = 8;

pub fn register(routes: &mut Routes) {
    routes.get("/api/budget/insights", insights);
}

/// Always the cycle under way, whatever the period asked for.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SafeToSpend {
    #[serde(with = "jdec")]
    pub liquid_checking_balance: Decimal,
    /// The recurring charges still due before the cycle ends, as a positive amount.
    #[serde(with = "jdec")]
    pub upcoming_recurring_expenses: Decimal,
    /// What the checking accounts hold that is not to live on until the cycle ends: the
    /// exceptional income of the cycle and a salary that landed early, less what was set aside
    /// since. Already out of `safe_to_spend`.
    #[serde(with = "jdec")]
    pub held_back: Decimal,
    #[serde(with = "jdec")]
    pub safe_to_spend: Decimal,
    pub cycle_end: NaiveDate,
    /// Today included.
    pub days_remaining_in_cycle: i64,
    #[serde(with = "jdec")]
    pub daily_safe_to_spend: Decimal,
}

/// Rates are fractions of the income less the exceptional one; absent without any.
#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavingsRates {
    /// The period's income flagged as exceptional, which neither rate counts.
    #[serde(with = "jdec")]
    pub exceptional_income: Decimal,
    #[serde(with = "jdec::option")]
    pub liquid_savings_rate: Option<Decimal>,
    pub has_mortgage: bool,
    #[serde(with = "jdec")]
    pub mortgage_principal_amortized: Decimal,
    #[serde(with = "jdec::option")]
    pub patrimonial_savings_rate: Option<Decimal>,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TopMerchant {
    pub name: String,
    pub merchant_brand_id: Option<i64>,
    pub merchant_color: Option<String>,
    pub merchant_monogram: Option<String>,
    pub visits: u32,
    #[serde(with = "jdec")]
    pub total: Decimal,
    /// Against the window of the same length just before; absent when nothing was spent there.
    #[serde(with = "jdec::option")]
    pub delta_percent: Option<Decimal>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InsightsResponse {
    pub safe_to_spend: SafeToSpend,
    pub savings: SavingsRates,
    pub top_merchants: Vec<TopMerchant>,
}

/// The money on the checking accounts that the rest of the cycle must not count on. What left
/// them for savings from the day it came is no longer there to hold back.
async fn held_back(
    state: &AppState,
    member_id: i64,
    lens: Lens,
    cycle: CycleRange,
) -> AppResult<Decimal> {
    let today = state.clock.today();
    let (rows, refs) =
        repo::movements(state, member_id, lens, cycle.start, today, Selection::All).await?;
    let checking: Vec<&Movement> = rows
        .iter()
        .filter(|tx| {
            refs.accounts.get(&tx.account_id).is_some_and(|a| {
                a.is_live() && AssetClass::of(a.account_type) == AssetClass::Current
            })
        })
        .collect();
    let (transfers, others): (Vec<_>, Vec<_>) =
        checking.into_iter().partition(|tx| tx.is_transfer(&refs));
    // An early salary already counts on the day after the cycle.
    let kept: Vec<_> = others
        .into_iter()
        .filter(|tx| tx.is_exceptional || tx.date > cycle.end)
        .collect();
    let Some(since) = kept.iter().map(|tx| tx.booked).min() else {
        return Ok(Decimal::ZERO);
    };
    let moved: Decimal = transfers
        .iter()
        .filter(|tx| tx.booked >= since)
        .map(|tx| tx.amount)
        .sum();
    let kept: Decimal = kept.iter().map(|tx| tx.amount).sum();
    Ok((kept + moved.min(Decimal::ZERO)).max(Decimal::ZERO))
}

async fn safe_to_spend(state: &AppState, member_id: i64, lens: Lens) -> AppResult<SafeToSpend> {
    let today = state.clock.today();
    let day = settings::cycle_start_day(&state.db, member_id).await?;
    let cycle = cycle::cycle_for(today, day);
    let days_left = (cycle.end - today).num_days();
    let balance = allocation::liquid_balance(state, member_id, lens).await?;
    let horizon = i32::try_from(days_left).unwrap_or(0);
    let ahead: Decimal = recurring::upcoming(state, member_id, lens, today, horizon)
        .await?
        .iter()
        .map(|o| o.expected_amount)
        .filter(|amount| *amount < Decimal::ZERO)
        .sum();
    let active = recurring::active(state, member_id, lens).await?;
    let late: Decimal = recurring::overdue(&active.series, cycle.start, today)
        .map(|s| s.expected_amount)
        .filter(|amount| *amount < Decimal::ZERO)
        .sum();
    let upcoming = jdec::negate(ahead + late);
    let held_back = held_back(state, member_id, lens, cycle).await?;
    let safe = balance - upcoming - held_back;
    let days_remaining = days_left + 1;
    Ok(SafeToSpend {
        liquid_checking_balance: balance,
        upcoming_recurring_expenses: upcoming,
        held_back,
        safe_to_spend: safe,
        cycle_end: cycle.end,
        days_remaining_in_cycle: days_remaining,
        daily_safe_to_spend: divide(safe, Decimal::from(days_remaining.max(1)), 2, HALF_UP),
    })
}

/// The principal of the installments due over the period so far, per the loans' own schedules.
async fn principal_paid(
    state: &AppState,
    perimeter: &Perimeter,
    from: NaiveDate,
    to: NaiveDate,
) -> AppResult<(bool, Decimal)> {
    let today = state.clock.today();
    let loan_ids: Vec<i64> = perimeter
        .accounts
        .iter()
        .filter(|a| a.account_type == AccountType::Loan)
        .map(|a| a.id)
        .collect();
    let mut paid = Decimal::ZERO;
    let mut scheduled = false;
    for debt in liabilities::debts_of_accounts(&state.db, &loan_ids).await? {
        let share = perimeter.share(debt.account_id, None);
        let table = loans::compute(&debt, today);
        scheduled |= !table.schedule.is_empty();
        let principal: Decimal = table
            .schedule
            .iter()
            .filter(|row| row.date >= from && row.date <= to.min(today))
            .map(|row| row.capital)
            .sum();
        paid += repo::weigh_eur(principal, share);
    }
    Ok((scheduled, paid))
}

#[derive(DbFromRow)]
struct MerchantRow {
    id: i64,
    merchant_label: Option<String>,
    counterparty: Option<String>,
    description: Option<String>,
}

struct Spent {
    name: String,
    brand_id: Option<i64>,
    color: Option<String>,
    monogram: Option<String>,
    visits: u32,
    total: Decimal,
}

/// What each merchant was paid, refunds taken off, keyed by brand or by name.
async fn by_merchant(
    state: &AppState,
    rows: &[Movement],
    refs: &Refs,
) -> AppResult<HashMap<String, Spent>> {
    let ids: Vec<i64> = rows.iter().map(|tx| tx.id).collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let names: Vec<MerchantRow> = crate::db::query_as(
        "SELECT id, merchant_label, counterparty, description FROM \"transaction\" \
         WHERE id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&state.db)
    .await?;
    let names: HashMap<i64, MerchantRow> = names.into_iter().map(|r| (r.id, r)).collect();
    let kb = state.ledger.knowledge_base(&state.db).await?;
    let mut out: HashMap<String, Spent> = HashMap::new();
    for tx in rows.iter().filter(|tx| !tx.is_transfer(refs)) {
        let (Some(spent), Some(row)) = (tx.spent(refs), names.get(&tx.id)) else {
            continue;
        };
        let label = row
            .merchant_label
            .clone()
            .filter(|l| !l.trim().is_empty())
            .unwrap_or_else(|| {
                merchants::normalize(row.counterparty.as_deref(), row.description.as_deref())
            });
        if label.is_empty() {
            continue;
        }
        let brand = resolve_brand(&kb, row.counterparty.as_deref(), &label);
        let key = brand.map_or_else(
            || recurring::label_key(&label),
            |brand| format!("brand:{}", brand.id),
        );
        let entry = out.entry(key).or_insert_with(|| Spent {
            name: brand.map_or(label, |b| b.display_name.clone()),
            brand_id: brand.map(|b| b.id),
            color: brand.and_then(|b| b.color.clone()),
            monogram: brand.and_then(|b| b.monogram.clone()),
            visits: 0,
            total: Decimal::ZERO,
        });
        entry.total += spent;
        entry.visits += u32::from(spent > Decimal::ZERO);
    }
    Ok(out)
}

/// The window just before [from, to], as long as what has elapsed of it. None for the whole
/// history, which nothing comes before.
fn previous_window(
    period: CashflowPeriod,
    from: NaiveDate,
    to: NaiveDate,
    today: NaiveDate,
    cycle_start_day: u32,
) -> Option<(NaiveDate, NaiveDate)> {
    let elapsed = u64::try_from((to.min(today) - from).num_days()).ok()?;
    let before = from.pred_opt()?;
    match period {
        CashflowPeriod::All => None,
        CashflowPeriod::Cycle => {
            let cycle = cycle::cycle_for(before, cycle_start_day);
            // A finished cycle compares whole, though months differ by a few days.
            let end = if to <= today {
                cycle.end
            } else {
                cycle
                    .start
                    .checked_add_days(Days::new(elapsed))?
                    .min(cycle.end)
            };
            Some((cycle.start, end))
        }
        CashflowPeriod::Ytd | CashflowPeriod::Custom => {
            Some((before.checked_sub_days(Days::new(elapsed))?, before))
        }
    }
}

pub async fn compute(
    state: &AppState,
    member_id: i64,
    req: PeriodRequest,
) -> AppResult<InsightsResponse> {
    let today = state.clock.today();
    let day = settings::cycle_start_day(&state.db, member_id).await?;
    let (period, from, to) = repo::resolve_period(&state.db, member_id, req, day).await?;
    let (rows, refs) =
        repo::movements(state, member_id, req.lens, from, to, Selection::All).await?;

    let mut sides = Sides::default();
    let mut exceptional_income = Decimal::ZERO;
    for tx in rows.iter().filter(|tx| !tx.is_transfer(&refs)) {
        if tx.is_exceptional {
            exceptional_income += tx.amount;
        } else {
            sides.add(tx, &refs);
        }
    }
    let totals = sides.settle();
    let net = totals.total_income - totals.total_expense;
    let perimeter = Perimeter::load(&state.db, member_id, req.lens).await?;
    let (has_mortgage, principal) = principal_paid(state, &perimeter, from, to).await?;
    let rate = |saved: Decimal| {
        (totals.total_income > Decimal::ZERO)
            .then(|| divide(saved, totals.total_income, 4, HALF_UP))
    };

    let before = match previous_window(period, from, to, today, day) {
        Some((start, end)) => {
            let (rows, refs) =
                repo::movements(state, member_id, req.lens, start, end, Selection::All).await?;
            by_merchant(state, &rows, &refs).await?
        }
        None => HashMap::new(),
    };
    let mut top: Vec<(String, Spent)> = by_merchant(state, &rows, &refs)
        .await?
        .into_iter()
        .filter(|(_, spent)| spent.total > Decimal::ZERO)
        .collect();
    top.sort_by(|(_, a), (_, b)| b.total.cmp(&a.total).then_with(|| a.name.cmp(&b.name)));
    let top_merchants = top
        .into_iter()
        .take(TOP_MERCHANTS)
        .map(|(key, spent)| TopMerchant {
            delta_percent: before
                .get(&key)
                .filter(|b| b.total > Decimal::ZERO)
                .map(|b| {
                    let change = (spent.total - b.total) * Decimal::ONE_HUNDRED;
                    divide(change, b.total, 1, HALF_UP)
                }),
            name: spent.name,
            merchant_brand_id: spent.brand_id,
            merchant_color: spent.color,
            merchant_monogram: spent.monogram,
            visits: spent.visits,
            total: spent.total,
        })
        .collect();

    Ok(InsightsResponse {
        safe_to_spend: safe_to_spend(state, member_id, req.lens).await?,
        savings: SavingsRates {
            exceptional_income,
            liquid_savings_rate: rate(net),
            has_mortgage,
            mortgage_principal_amortized: principal,
            patrimonial_savings_rate: rate(net + principal),
        },
        top_merchants,
    })
}

async fn insights(
    State(state): State<AppState>,
    auth: Auth,
    params: Params,
) -> AppResult<axum::Json<InsightsResponse>> {
    let req = params.period_request(state.clock.today())?;
    Ok(axum::Json(compute(&state, auth.member_id, req).await?))
}
