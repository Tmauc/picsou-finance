//! The couple cockpit: what the joint accounts hold and cost, what each partner should pay in,
//! and where the shared Tricounts stand.

use std::collections::{HashMap, HashSet};

use axum::extract::State;
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::Serialize;

use super::cycle::{self, CycleRange};
use super::history::{self, History, Monthly};
use super::lens::{self, Lens, Perimeter, Scope};
use super::recurring::{self, Series};
use super::repo::{self, Movement};
use super::{allocation, jdec, settings};
use crate::AppState;
use crate::auth::Auth;
use crate::connectors::tricount::{self, SharedExpense};
use crate::error::AppResult;
use crate::ledger::access;
use crate::ledger::decimal::{HALF_UP, divide};
use crate::ledger::model::{Account, AssetClass, Category, CategoryKind, RecurringCadence};
use crate::routes::Routes;

/// The averages on offer, in complete pay cycles.
const WINDOWS: [usize; 3] = [3, 6, 12];
/// The member's income is read over this many complete cycles at most.
const INCOME_MONTHS: usize = 6;
const TOP_CATEGORIES: usize = 8;

pub fn register(routes: &mut Routes) {
    routes.get("/api/budget/couple-balance", couple_balance);
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JointAccount {
    pub id: i64,
    pub name: String,
    #[serde(with = "jdec")]
    pub balance: Decimal,
    /// The member's own share of the account.
    #[serde(with = "jdec")]
    pub share_percent: Decimal,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JointCategory {
    pub category_id: Option<i64>,
    pub name: Option<String>,
    pub color: Option<String>,
    #[serde(with = "jdec")]
    pub monthly_amount: Decimal,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JointWindow {
    pub months: usize,
    /// The complete cycles really averaged: fewer than `months` on a young account.
    pub months_covered: usize,
    /// Everything spent from the joint accounts, per month.
    #[serde(with = "jdec")]
    pub burn_rate: Decimal,
    /// The same without the quarterly and yearly charges, which `monthly_provision` spreads.
    #[serde(with = "jdec")]
    pub everyday_rate: Decimal,
    #[serde(with = "jdec")]
    pub monthly_need: Decimal,
    /// `monthly_need` split in two.
    #[serde(with = "jdec")]
    pub equal_contribution: Decimal,
    /// What the joint current accounts receive from outside: contributions and income.
    #[serde(with = "jdec")]
    pub monthly_funding: Decimal,
    /// `monthly_funding` less `monthly_need`: below zero the pot runs down.
    #[serde(with = "jdec")]
    pub monthly_delta: Decimal,
    /// How long the balance lasts at the burn rate; absent when nothing is spent.
    #[serde(with = "jdec::option")]
    pub runway_months: Option<Decimal>,
    pub categories: Vec<JointCategory>,
    /// The complete cycles the Tricount averages cover, from its first expense on.
    pub tricount_months_covered: usize,
    /// Every Tricount expense at 100%, whoever paid, per month.
    #[serde(with = "jdec")]
    pub tricount_monthly_avg: Decimal,
    pub tricount_categories: Vec<JointCategory>,
    /// The joint accounts and the Tricounts together: an expense on both counts once.
    pub combined_categories: Vec<JointCategory>,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Provision {
    pub series_id: i64,
    pub label: String,
    pub cadence: RecurringCadence,
    #[serde(with = "jdec")]
    pub amount: Decimal,
    #[serde(with = "jdec")]
    pub monthly_amount: Decimal,
    pub next_due_date: Option<NaiveDate>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoupleBalanceResponse {
    pub joint_accounts: Vec<JointAccount>,
    #[serde(with = "jdec")]
    pub joint_balance: Decimal,
    pub windows: Vec<JointWindow>,
    #[serde(with = "jdec")]
    pub monthly_provision: Decimal,
    pub provisions: Vec<Provision>,
    /// The member's average monthly income, their own share only.
    #[serde(with = "jdec")]
    pub monthly_income: Decimal,
    pub income_months_covered: usize,
    pub tricounts: Vec<tricount::Bridge>,
}

fn provisions(series: &[Series]) -> Vec<Provision> {
    series
        .iter()
        .filter(|s| s.expected_amount < Decimal::ZERO)
        .filter_map(|s| {
            Some(Provision {
                series_id: s.id,
                label: s.label.clone(),
                cadence: s.cadence,
                amount: jdec::negate(s.expected_amount),
                monthly_amount: recurring::monthly_provision(
                    s.cadence,
                    jdec::negate(s.expected_amount),
                )?,
                next_due_date: s.next_due_date,
            })
        })
        .collect()
}

impl JointCategory {
    fn new(category: Option<&Category>, monthly_amount: Decimal) -> Self {
        Self {
            category_id: category.map(|c| c.id),
            name: category.map(|c| c.name.clone()),
            color: category.map(|c| c.color.clone()),
            monthly_amount,
        }
    }
}

/// The expenses of the member's Tricounts, and the complete cycles since the first one.
struct TricountSpending {
    cycles: Vec<CycleRange>,
    expenses: Vec<SharedExpense>,
    categories: HashMap<i64, Category>,
}

struct TricountWindow {
    months_covered: usize,
    monthly_avg: Decimal,
    categories: Vec<JointCategory>,
    /// The same without the expenses the joint accounts paid.
    beside_joint: Vec<JointCategory>,
}

impl TricountSpending {
    async fn load(state: &AppState, member_id: i64) -> AppResult<Self> {
        let mut expenses = tricount::shared_expenses(state, member_id).await?;
        let household = Lens {
            scope: Scope::Household,
            off_net_worth: true,
        };
        let bridge = Perimeter::load(&state.db, member_id, household)
            .await?
            .categories(state, member_id)
            .await?;
        for expense in &mut expenses {
            expense.category_id = expense.category_id.map(|id| bridge.own(id));
        }
        let ids: Vec<i64> = expenses.iter().filter_map(|e| e.category_id).collect();
        let day = settings::cycle_start_day(&state.db, member_id).await?;
        let first = expenses.iter().map(|e| e.date).min();
        Ok(Self {
            cycles: cycle::complete_since(first, state.clock.today(), day, 12),
            categories: repo::categories_by_ids(&state.db, &ids).await?,
            expenses,
        })
    }

    /// What the expenses `keep` takes cost per month over the last `months` cycles, in all and
    /// per category, the largest first.
    fn over(
        &self,
        months: usize,
        keep: impl Fn(&SharedExpense) -> bool,
    ) -> (Decimal, Vec<JointCategory>) {
        let cycles = self.cycles.get(..months).unwrap_or(&self.cycles);
        let mut totals: HashMap<Option<i64>, Decimal> = HashMap::new();
        for expense in &self.expenses {
            if cycles.iter().any(|c| c.contains(expense.date)) && keep(expense) {
                *totals.entry(expense.category_id).or_default() += expense.amount;
            }
        }
        let per_month = |total| history::per_month(total, cycles.len());
        let total = per_month(totals.values().sum());
        let mut categories: Vec<_> = totals
            .into_iter()
            .map(|(id, total)| {
                let category = id.and_then(|id| self.categories.get(&id));
                JointCategory::new(category, per_month(total))
            })
            .collect();
        rank(&mut categories);
        (total, categories)
    }

    fn window(&self, months: usize, on_joint: &HashSet<i64>) -> TricountWindow {
        let (monthly_avg, categories) = self.over(months, |_| true);
        let paid_by_joint =
            |e: &SharedExpense| e.transaction_ids.iter().any(|id| on_joint.contains(id));
        TricountWindow {
            months_covered: months.min(self.cycles.len()),
            monthly_avg,
            categories,
            beside_joint: self.over(months, |e| !paid_by_joint(e)).1,
        }
    }
}

fn rank(categories: &mut [JointCategory]) {
    categories.sort_by_key(|c| (std::cmp::Reverse(c.monthly_amount), c.category_id));
}

/// Both lists as one, a category they share added up.
fn combined(mut joint: Vec<JointCategory>, tricount: Vec<JointCategory>) -> Vec<JointCategory> {
    for extra in tricount {
        match joint
            .iter_mut()
            .find(|c| c.category_id == extra.category_id)
        {
            Some(known) => known.monthly_amount += extra.monthly_amount,
            None => joint.push(extra),
        }
    }
    rank(&mut joint);
    joint.truncate(TOP_CATEGORIES);
    joint
}

fn window(
    months: usize,
    all: Monthly,
    everyday: &Monthly,
    monthly_funding: Decimal,
    provision: Decimal,
    balance: Decimal,
    mut tricount: TricountWindow,
) -> JointWindow {
    let burn_rate = all.expense();
    let everyday_rate = everyday.expense();
    let monthly_need = everyday_rate + provision;
    let months_covered = all.months;
    let mut categories: Vec<_> = all
        .totals
        .ranked_expenses()
        .into_iter()
        .map(|(category, total)| JointCategory::new(category.as_ref(), everyday.average(total)))
        .collect();
    let combined_categories = combined(categories.clone(), tricount.beside_joint);
    categories.truncate(TOP_CATEGORIES);
    tricount.categories.truncate(TOP_CATEGORIES);
    JointWindow {
        months,
        months_covered,
        burn_rate,
        everyday_rate,
        monthly_need,
        equal_contribution: divide(monthly_need, Decimal::TWO, 2, HALF_UP),
        monthly_funding,
        monthly_delta: monthly_funding - monthly_need,
        runway_months: (burn_rate > Decimal::ZERO)
            .then(|| divide(balance.max(Decimal::ZERO), burn_rate, 1, HALF_UP)),
        categories,
        tricount_months_covered: tricount.months_covered,
        tricount_monthly_avg: tricount.monthly_avg,
        tricount_categories: tricount.categories,
        combined_categories,
    }
}

/// The joint current accounts, closed ones included.
async fn joint_current(state: &AppState, member_id: i64) -> AppResult<Vec<Account>> {
    let mut accounts = Perimeter::load(&state.db, member_id, JOINT).await?.accounts;
    let co_payer = lens::co_payer_accounts(&state.db, member_id).await?;
    accounts.retain(|a| {
        AssetClass::of(a.account_type) == AssetClass::Current && !co_payer.contains(&a.id)
    });
    Ok(accounts)
}

async fn joint_accounts(
    state: &AppState,
    member_id: i64,
    accounts: Vec<Account>,
) -> AppResult<Vec<JointAccount>> {
    let shares = access::shares_for(&mut state.db.pool_handle(), &accounts, member_id).await?;
    let balances = allocation::balances_eur(state, &accounts).await?;
    Ok(accounts
        .into_iter()
        .map(|a| JointAccount {
            balance: balances.get(&a.id).copied().unwrap_or_default(),
            share_percent: shares.get(&a.id).copied().unwrap_or_default().normalize(),
            id: a.id,
            name: a.name,
        })
        .collect())
}

const JOINT: Lens = Lens {
    scope: Scope::Joint,
    off_net_worth: true,
};

pub async fn compute(state: &AppState, member_id: i64) -> AppResult<CoupleBalanceResponse> {
    let mut joint_current = joint_current(state, member_id).await?;
    // A closed joint account still explains what the couple spent and paid in.
    let current_ids: HashSet<i64> = joint_current.iter().map(|a| a.id).collect();
    joint_current.retain(Account::is_live);
    let joint_accounts = joint_accounts(state, member_id, joint_current).await?;
    let joint_balance = allocation::liquid_balance(state, member_id, JOINT).await?;
    let active = recurring::active(state, member_id, JOINT).await?;
    let provisions = provisions(&active.series);
    let monthly_provision = provisions.iter().map(|p| p.monthly_amount).sum();

    // The Tricount has its own balance: what the partner paid there left no joint account.
    let co_payer = lens::co_payer_accounts(&state.db, member_id).await?;
    let history = History::load(state, member_id, JOINT, 12).await?;
    let tricount = TricountSpending::load(state, member_id).await?;
    let provisioned = |id: i64| {
        active
            .paid_by
            .get(&id)
            .is_some_and(|series| provisions.iter().any(|p| p.series_id == *series))
    };
    let windows = WINDOWS
        .into_iter()
        .map(|months| {
            let pot = |tx: &Movement| !co_payer.contains(&tx.account_id);
            let current = |id: i64| current_ids.contains(&id);
            let all = history.over(months, pot);
            let everyday = history.over(months, |tx| pot(tx) && !provisioned(tx.id));
            let earned = history.over(months, |tx| current(tx.account_id));
            let transferred = history.funded(months, pot, current);
            let on_joint = history.settled(months, pot).map(|tx| tx.id).collect();
            let funding = earned.average(earned.totals.total_income + transferred);
            window(
                months,
                all,
                &everyday,
                funding,
                monthly_provision,
                joint_balance,
                tricount.window(months, &on_joint),
            )
        })
        .collect();

    let own = History::load(state, member_id, Lens::default(), INCOME_MONTHS).await?;
    let income = own.over(INCOME_MONTHS, |tx| {
        tx.category(own.refs())
            .is_some_and(|c| c.kind == CategoryKind::Income)
    });
    Ok(CoupleBalanceResponse {
        joint_accounts,
        joint_balance,
        windows,
        monthly_provision,
        provisions,
        monthly_income: income.income(),
        income_months_covered: income.months,
        tricounts: tricount::bridges(state, member_id).await?,
    })
}

async fn couple_balance(
    State(state): State<AppState>,
    auth: Auth,
) -> AppResult<axum::Json<CoupleBalanceResponse>> {
    Ok(axum::Json(compute(&state, auth.member_id).await?))
}
