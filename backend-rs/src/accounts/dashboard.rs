//! DashboardService: totals, net-worth history over the range, distributions, liabilities and
//! goal summaries of the member's visible accounts.

use std::collections::{HashMap, HashSet};

use axum::extract::{RawQuery, State};
use chrono::{Datelike, NaiveDate};
use rust_decimal::{Decimal, RoundingStrategy};
use serde::Serialize;

use super::history::{NetWorthPoint, build_history_preloaded};
use super::jdecimal;
use super::query::Params;
use super::scale::{add, sub};
use crate::AppState;
use crate::auth::Auth;
use crate::error::AppResult;
use crate::ledger::decimal::divide;
use crate::ledger::model::{Account, AccountType, CardNature};
use crate::ledger::{access, loans, valuation};

const HUNDRED: Decimal = Decimal::from_parts(100, 0, 0, false, 0);

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardResponse {
    #[serde(with = "jdecimal")]
    total_net_worth: Decimal,
    #[serde(with = "jdecimal")]
    total_liabilities: Decimal,
    #[serde(with = "jdecimal::option")]
    total_monthly_payment: Option<Decimal>,
    /// The loans of the liabilities added up; absent when none has a schedule.
    loan_breakdown: Option<LoanBreakdown>,
    net_worth_history: Vec<NetWorthPoint>,
    distribution: Vec<DistributionItem>,
    assets: Vec<DistributionItem>,
    liabilities: Vec<LiabilityEntry>,
    goal_summaries: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DistributionItem {
    account_id: i64,
    name: String,
    color: String,
    #[serde(with = "jdecimal")]
    balance_eur: Decimal,
    /// A Java double, rounded to two places with Math.round.
    #[serde(with = "jdecimal::double")]
    percentage: Decimal,
    account_type: AccountType,
    has_holdings: bool,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiabilityEntry {
    account_id: i64,
    name: String,
    color: String,
    #[serde(with = "jdecimal")]
    balance_eur: Decimal,
    #[serde(with = "jdecimal::double")]
    percentage: Decimal,
    account_type: AccountType,
    has_holdings: bool,
    #[serde(with = "jdecimal::option")]
    monthly_payment: Option<Decimal>,
    #[serde(with = "jdecimal::double::option")]
    percent_paid: Option<Decimal>,
    #[serde(with = "jdecimal::option")]
    payment_due_amount_eur: Option<Decimal>,
    payment_due_date: Option<NaiveDate>,
    /// A loan with a schedule only.
    breakdown: Option<LoanBreakdown>,
    /// A card's nature: the liabilities card reads a past due date as the last statement only
    /// for a deferred-debit card.
    card_nature: Option<CardNature>,
}

/// Where a loan's installments go, in euros and for the viewer's share: the latest installment paid
/// (the first one before any), and everything paid so far.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoanBreakdown {
    #[serde(with = "jdecimal")]
    monthly_principal: Decimal,
    #[serde(with = "jdecimal")]
    monthly_interest: Decimal,
    #[serde(with = "jdecimal")]
    monthly_insurance: Decimal,
    /// The principal's part of the installment, insurance included.
    #[serde(with = "jdecimal::double")]
    principal_share_percent: Decimal,
    #[serde(with = "jdecimal")]
    paid_principal_total: Decimal,
    #[serde(with = "jdecimal")]
    paid_interest_total: Decimal,
    #[serde(with = "jdecimal")]
    paid_insurance_total: Decimal,
    #[serde(with = "jdecimal")]
    initial_principal: Decimal,
}

/// The amounts of a [`LoanBreakdown`], in its field order without the percentage.
type LoanAmounts = [Decimal; 7];

fn loan_amounts(summary: &loans::LoanSummary) -> LoanAmounts {
    // A loan paid off has no installment any more.
    let monthly = |amount| {
        if summary.remaining_installments == 0 {
            Decimal::ZERO
        } else {
            amount
        }
    };
    [
        monthly(summary.monthly_capital),
        monthly(summary.monthly_interest),
        monthly(summary.monthly_insurance),
        summary.capital_repaid,
        summary.interest_repaid,
        summary.insurance_repaid,
        summary.total_capital_cost,
    ]
}

impl From<LoanAmounts> for LoanBreakdown {
    fn from(amounts: LoanAmounts) -> Self {
        let [
            principal,
            interest,
            insurance,
            paid_principal,
            paid_interest,
            paid_insurance,
            initial,
        ] = amounts;
        Self {
            monthly_principal: principal,
            monthly_interest: interest,
            monthly_insurance: insurance,
            principal_share_percent: percentage(principal, principal + interest + insurance),
            paid_principal_total: paid_principal,
            paid_interest_total: paid_interest,
            paid_insurance_total: paid_insurance,
            initial_principal: initial,
        }
    }
}

/// The months of history a dashboard range shows; the range never filters the totals.
pub fn range_months(range: Option<&str>, today: NaiveDate) -> i32 {
    match range.unwrap_or("1Y") {
        "7D" | "1M" => 1,
        "3M" => 3,
        "YTD" => today.month() as i32,
        "ALL" => 1200,
        _ => 12,
    }
}

/// Math.round(x * 100) / 100.0: half rounds toward positive infinity.
fn round_cents(x: Decimal) -> Decimal {
    ((x * HUNDRED) + Decimal::new(5, 1)).floor() / HUNDRED
}

fn percentage(balance: Decimal, divisor: Decimal) -> Decimal {
    if divisor > Decimal::ZERO {
        round_cents(divide(balance, divisor, 6, RoundingStrategy::MidpointAwayFromZero) * HUNDRED)
    } else {
        Decimal::ZERO
    }
}

fn distribution(
    accounts: &[&Account],
    divisor: Decimal,
    holding_counts: &HashMap<i64, usize>,
    values: &HashMap<i64, Decimal>,
    liabilities_only: bool,
) -> Vec<DistributionItem> {
    accounts
        .iter()
        .filter(|a| {
            a.parent_account_id.is_none() && liabilities_only == a.account_type.is_liability()
        })
        .map(|a| {
            let balance = values.get(&a.id).copied().unwrap_or(Decimal::ZERO);
            DistributionItem {
                account_id: a.id,
                name: a.name.clone(),
                color: a.color.clone(),
                balance_eur: balance,
                percentage: percentage(balance, divisor),
                account_type: a.account_type,
                has_holdings: holding_counts.get(&a.id).copied().unwrap_or(0) > 0,
            }
        })
        .collect()
}

pub async fn get_dashboard(
    State(state): State<AppState>,
    auth: Auth,
    RawQuery(query): RawQuery,
) -> AppResult<axum::Json<DashboardResponse>> {
    let range = Params::parse(query.as_deref()).string("range");
    let member_id = auth.member_id;
    let today = state.clock.today();
    let prices = &*state.ledger.prices;
    let mut conn = state.db.pool_handle();
    let mut visible = access::readable_accounts(&mut conn, member_id).await?;
    super::scale::fix_accounts(&mut visible);
    visible.retain(|a| a.is_displayed() && !a.exclude_from_net_worth);
    let shares = access::shares_for(&mut conn, &visible, member_id).await?;
    let batch = valuation::ValuationBatch::load(&mut conn, &visible).await?;
    valuation::prefetch_batch(prices, &visible, &batch, today).await;
    let holding_counts: HashMap<i64, usize> = visible
        .iter()
        .map(|a| (a.id, batch.holdings.get(&a.id).map_or(0, Vec::len)))
        .collect();

    // A closed account keeps its place in the history, and counts for nothing today.
    let live: Vec<Account> = visible.iter().filter(|a| a.is_live()).cloned().collect();
    let mut total_assets = Decimal::ZERO;
    let mut total_liabilities = Decimal::ZERO;
    let mut values: HashMap<i64, Decimal> = HashMap::new();
    // Child accounts (pockets) are already inside their parent's balance.
    let top_level_accounts: Vec<Account> = visible
        .iter()
        .filter(|a| a.parent_account_id.is_none())
        .cloned()
        .collect();
    let mut valuations: HashMap<i64, valuation::Valuation> =
        HashMap::with_capacity(top_level_accounts.len());
    for a in &top_level_accounts {
        let val = valuation::valuation_from_batch(prices, a, &batch, today).await;
        valuations.insert(a.id, val);
        if !a.is_live() {
            continue;
        }
        let value = match a.account_type {
            AccountType::Loan => val.live_eur,
            AccountType::CreditCard => {
                -prices
                    .to_eur(
                        Some(a.current_balance),
                        &a.currency,
                        a.ticker.as_deref(),
                        today,
                    )
                    .await
            }
            _ if holding_counts[&a.id] == 0 => {
                prices
                    .to_eur(
                        Some(a.current_balance),
                        &a.currency,
                        a.ticker.as_deref(),
                        today,
                    )
                    .await
            }
            _ => val.live_eur,
        };
        let share = shares.get(&a.id).copied().unwrap_or(Decimal::ZERO);
        let value = access::weigh(value, share);
        values.insert(a.id, value);
        if a.account_type.is_liability() {
            total_liabilities = add(total_liabilities, value);
        } else {
            total_assets = add(total_assets, value);
        }
    }
    let total_net_worth = sub(total_assets, total_liabilities);

    let months = range_months(range.as_deref(), today);
    let history = build_history_preloaded(
        &state,
        &mut conn,
        &top_level_accounts,
        &shares,
        months,
        false,
        &batch,
        &valuations,
    )
    .await?;

    let all: Vec<&Account> = live.iter().collect();
    let distributable: Vec<&Account> = live
        .iter()
        .filter(|a| !a.account_type.is_liability() && a.account_type != AccountType::PeerLoan)
        .collect();
    let distributable_total: Decimal = distributable
        .iter()
        .map(|a| values.get(&a.id).copied().unwrap_or(Decimal::ZERO))
        .fold(Decimal::ZERO, add);
    let distribution_items = distribution(
        &distributable,
        distributable_total,
        &holding_counts,
        &values,
        false,
    );
    let assets = distribution(&all, total_assets, &holding_counts, &values, false);
    let raw_liabilities = distribution(&all, total_liabilities, &holding_counts, &values, true);

    let debts = &batch.debts;
    let by_id: HashMap<i64, &Account> = visible.iter().map(|a| (a.id, a)).collect();
    let mut total_monthly: Option<Decimal> = None;
    let mut total_loans: Option<LoanAmounts> = None;
    let mut entries = Vec::with_capacity(raw_liabilities.len());
    for item in raw_liabilities {
        let a = by_id[&item.account_id];
        let share = shares.get(&a.id).copied().unwrap_or(Decimal::ZERO);
        let (mut due_amount, mut due_date) = (None, None);
        if a.account_type == AccountType::CreditCard {
            if let Some(amount) = a.payment_due_amount {
                due_amount = Some(access::weigh(
                    prices
                        .to_eur(Some(amount), &a.currency, a.ticker.as_deref(), today)
                        .await,
                    share,
                ));
            }
            due_date = a.payment_due_date;
        }
        let (mut monthly, mut percent_paid, mut breakdown) = (None, None, None);
        if let Some(debt) = debts.get(&a.id) {
            let schedule = (a.account_type == AccountType::Loan && loans::has_schedule(debt))
                .then(|| loans::compute(debt, today).summary);
            if let Some(summary) = &schedule {
                let mut amounts = loan_amounts(summary);
                for amount in &mut amounts {
                    let eur = prices
                        .to_eur(Some(*amount), &a.currency, a.ticker.as_deref(), today)
                        .await;
                    *amount = access::weigh(eur, share);
                }
                let total = total_loans.get_or_insert_default();
                for (sum, amount) in total.iter_mut().zip(amounts) {
                    *sum += amount;
                }
                breakdown = Some(LoanBreakdown::from(amounts));
            }
            if let Some(m) = loans::resolve_monthly_payment(debt) {
                let monthly_eur = prices
                    .to_eur(Some(m), &a.currency, a.ticker.as_deref(), today)
                    .await;
                monthly = Some(access::weigh(monthly_eur, share));
            }
            if debt.borrowed_amount > Decimal::ZERO {
                let remaining_native = schedule
                    .map_or(a.current_balance, |summary| summary.remaining_balance)
                    .abs();
                let repaid = sub(debt.borrowed_amount, remaining_native);
                let paid = divide(
                    repaid,
                    debt.borrowed_amount,
                    6,
                    RoundingStrategy::MidpointAwayFromZero,
                ) * HUNDRED;
                percent_paid = Some(paid.clamp(Decimal::ZERO, HUNDRED));
            }
            if let Some(m) = monthly {
                total_monthly = Some(total_monthly.unwrap_or(Decimal::ZERO) + m);
            }
        }
        entries.push(LiabilityEntry {
            account_id: item.account_id,
            name: item.name,
            color: item.color,
            balance_eur: item.balance_eur,
            percentage: item.percentage,
            account_type: item.account_type,
            has_holdings: item.has_holdings,
            monthly_payment: monthly,
            percent_paid,
            payment_due_amount_eur: due_amount,
            payment_due_date: due_date,
            breakdown,
            card_nature: a
                .card_nature
                .filter(|_| a.account_type == AccountType::CreditCard),
        });
    }
    let visible_ids: HashSet<i64> = visible.iter().map(|a| a.id).collect();
    let goal_summaries = state
        .accounts
        .goals
        .summaries_preloaded(&state, &mut conn, member_id, &shares, &batch, &visible_ids)
        .await?;
    Ok(axum::Json(DashboardResponse {
        total_net_worth,
        total_liabilities,
        total_monthly_payment: total_monthly,
        loan_breakdown: total_loans.map(LoanBreakdown::from),
        net_worth_history: history,
        distribution: distribution_items,
        assets,
        liabilities: entries,
        goal_summaries,
    }))
}
