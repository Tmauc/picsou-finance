//! Why the net worth moved over a period (money set aside, loan principal paid, markets and
//! property), and the figures a financial-independence simulation starts from.
//!
//! It lives in the budget module because both halves read the same perimeter and the same average
//! spending as the budget views. `me` weighs each account by the member's share; `household` takes
//! every account the member can read at 100%, as the budget does.

use std::collections::HashMap;
use std::str::FromStr;

use axum::extract::State;
use chrono::{Datelike, NaiveDate};
use rust_decimal::Decimal;
use serde::Serialize;

use super::history::History;
use super::jdec;
use super::lens::{Lens, Scope};
use super::params::Params;
use crate::AppState;
use crate::accounts::history::minus_months;
use crate::accounts::scale::fix_accounts;
use crate::auth::Auth;
use crate::db::DbHandle;
use crate::error::{AppError, AppResult};
use crate::ledger::decimal::{HALF_UP, divide, set_scale};
use crate::ledger::model::{Account, AccountType, Debt};
use crate::ledger::prices::PriceRead;
use crate::ledger::snapshots::{self, SnapshotPoint};
use crate::ledger::valuation::{self, ValuationBatch};
use crate::ledger::{access, loans};
use crate::routes::Routes;

/// The complete pay cycles the average spending and saving read.
const TRAILING_MONTHS: usize = 12;
/// What is taken on a gain withdrawn today, in percent, at the French rates of 2026: 12.8% of income
/// tax and 18.6% of social levies on CTO, 18.6% of social levies on PEA / PER / employee savings,
/// and 17.2% on life insurance. Orders of magnitude, not a tax return.
const CTO_RATE: Decimal = Decimal::from_parts(314, 0, 0, false, 1);
const PEA_RATE: Decimal = Decimal::from_parts(186, 0, 0, false, 1);
const ASSURANCE_VIE_RATE: Decimal = Decimal::from_parts(172, 0, 0, false, 1);

pub fn register(routes: &mut Routes) {
    routes.get("/api/wealth/attribution", attribution);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Period {
    Months(i32),
    YearToDate,
    All,
}

impl FromStr for Period {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, ()> {
        Ok(match value.to_ascii_lowercase().as_str() {
            "1m" => Self::Months(1),
            "3m" => Self::Months(3),
            "6m" => Self::Months(6),
            "1y" => Self::Months(12),
            "ytd" => Self::YearToDate,
            "all" => Self::All,
            _ => return Err(()),
        })
    }
}

impl Period {
    /// The day the period starts from, at its close. None: as far back as the history goes.
    fn start(self, today: NaiveDate) -> Option<NaiveDate> {
        match self {
            Self::Months(months) => Some(minus_months(today, months)),
            Self::YearToDate => NaiveDate::from_ymd_opt(today.year() - 1, 12, 31),
            Self::All => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TaxBucketKind {
    Cto,
    Pea,
    AssuranceVie,
    TaxFree,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxBucket {
    pub kind: TaxBucketKind,
    #[serde(with = "jdec")]
    pub amount: Decimal,
    /// The gains of the accounts that have one; a loss elsewhere does not offset them.
    #[serde(with = "jdec")]
    pub latent_gain: Decimal,
    #[serde(with = "jdec")]
    pub tax_rate_percent: Decimal,
    #[serde(with = "jdec")]
    pub latent_tax: Decimal,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveLoan {
    pub account_id: i64,
    pub name: String,
    /// Both amounts are already weighed by `share_percent`.
    #[serde(with = "jdec")]
    pub remaining_balance: Decimal,
    #[serde(with = "jdec")]
    pub monthly_payment: Decimal,
    /// None when neither a schedule nor a payment says when it ends.
    pub remaining_months: Option<u32>,
    /// Whether it counts in the real estate equity. Another loan is taken off the liquid net worth.
    pub linked_to_property: bool,
    #[serde(with = "jdec")]
    pub share_percent: Decimal,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttributionResponse {
    pub scope: Scope,
    pub from: NaiveDate,
    pub to: NaiveDate,
    #[serde(with = "jdec")]
    pub start_net_worth: Decimal,
    #[serde(with = "jdec")]
    pub end_net_worth: Decimal,
    #[serde(with = "jdec")]
    pub total_delta: Decimal,
    #[serde(with = "jdec")]
    pub financial_savings: Decimal,
    #[serde(with = "jdec")]
    pub mortgage_principal_paid: Decimal,
    #[serde(with = "jdec")]
    pub market_and_property_effect: Decimal,
    /// Accounts first recorded after `from`: they count from their first record.
    pub partial_accounts: usize,
    #[serde(with = "jdec")]
    pub liquid_net_worth: Decimal,
    #[serde(with = "jdec")]
    pub real_estate_net_equity: Decimal,
    #[serde(with = "jdec")]
    pub cash_reserve: Decimal,
    #[serde(with = "jdec")]
    pub monthly_burn_rate: Decimal,
    /// None without any spending to divide by.
    #[serde(with = "jdec::option")]
    pub emergency_fund_months: Option<Decimal>,
    /// How many complete pay cycles the averages read, 12 at most.
    pub trailing_months: usize,
    #[serde(with = "jdec")]
    pub trailing_annual_expenses: Decimal,
    #[serde(with = "jdec")]
    pub trailing_monthly_savings: Decimal,
    pub active_loans: Vec<ActiveLoan>,
    pub tax_buckets: Vec<TaxBucket>,
}

fn cents(value: Decimal) -> Decimal {
    set_scale(value, 2, HALF_UP)
}

/// What an account holds and what was put in it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Worth {
    value: Decimal,
    cost: Decimal,
}

/// What moved an account over the period, for the whole account. What neither part explains is the
/// market's.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Move {
    start: Decimal,
    end: Decimal,
    savings: Decimal,
    principal: Decimal,
}

impl Move {
    /// A loan from `owed` at the start to `owes` at the end. `drawn` is what was borrowed during the
    /// period: it counts against the savings, where the cash or the property it paid for shows up.
    fn loan(owed: Decimal, drawn: Decimal, owes: Decimal) -> Self {
        let principal = (owed + drawn - owes).max(Decimal::ZERO);
        Self {
            start: -owed,
            end: -owes,
            savings: owed - owes - principal,
            principal,
        }
    }

    fn account(start: Worth, end: Worth) -> Self {
        Self {
            start: start.value,
            end: end.value,
            savings: end.cost - start.cost,
            principal: Decimal::ZERO,
        }
    }

    /// An account emptied during the period: what it held last left for another one.
    fn closed(start: Worth, last: Worth) -> Self {
        Self {
            start: start.value,
            end: Decimal::ZERO,
            savings: last.cost - start.cost - last.value,
            principal: Decimal::ZERO,
        }
    }
}

/// Whether the recorded cost says what was put in. Elsewhere only the balance does: the cost of a
/// cash account is its balance.
fn has_cost(kind: AccountType) -> bool {
    !kind.is_ledger() && kind != AccountType::PeerLoan
}

fn is_cash(kind: AccountType) -> bool {
    use AccountType::*;
    matches!(
        kind,
        Checking | Savings | Lep | LivretA | Ldds | LivretJeune | Pel | Cel
    )
}

fn tax_bucket(kind: AccountType) -> TaxBucketKind {
    use AccountType::*;
    match kind {
        CompteTitres | Brokerage | Crypto | PreciousMetals | Scpi | Crowdfunding => {
            TaxBucketKind::Cto
        }
        Pea | Per | EmployeeSavings => TaxBucketKind::Pea,
        AssuranceVie => TaxBucketKind::AssuranceVie,
        _ => TaxBucketKind::TaxFree,
    }
}

fn tax_rate(kind: TaxBucketKind) -> Decimal {
    match kind {
        TaxBucketKind::Cto => CTO_RATE,
        TaxBucketKind::Pea => PEA_RATE,
        TaxBucketKind::AssuranceVie => ASSURANCE_VIE_RATE,
        TaxBucketKind::TaxFree => Decimal::ZERO,
    }
}

/// Everything read once for the accounts in scope.
struct Book<'a> {
    prices: &'a dyn PriceRead,
    today: NaiveDate,
    from: NaiveDate,
    batch: ValuationBatch,
    /// Oldest first, from the last one on or before `from`.
    records: HashMap<i64, Vec<SnapshotPoint>>,
    purchases: HashMap<i64, NaiveDate>,
}

impl Book<'_> {
    fn debt(&self, account: &Account) -> Option<&Debt> {
        self.batch.debts.get(&account.id)
    }

    /// Whether the account began after `from`, as far as its own dates say.
    fn began(&self, account: &Account) -> bool {
        let date = match account.account_type {
            AccountType::RealEstate => self.purchases.get(&account.id).copied(),
            AccountType::Loan => self.debt(account).and_then(|d| d.start_date),
            _ => None,
        };
        date.or(account.opened_at).is_some_and(|d| d > self.from)
    }

    fn record(&self, account: &Account, until: NaiveDate) -> Option<Worth> {
        let records = self.records.get(&account.id)?;
        records
            .iter()
            .rev()
            .find(|r| r.date <= until)
            .map(|r| self.worth(account, r))
    }

    fn worth(&self, account: &Account, record: &SnapshotPoint) -> Worth {
        let cost = if has_cost(account.account_type) {
            record.invested_amount
        } else {
            record.balance
        };
        Worth {
            value: record.balance,
            cost,
        }
    }

    /// The last record before it closed that still held something.
    fn last_held(&self, account: &Account) -> Worth {
        let until = account.closed_at.unwrap_or(self.today);
        self.records
            .get(&account.id)
            .and_then(|records| {
                records
                    .iter()
                    .rev()
                    .find(|r| r.date <= until && !r.balance.is_zero())
            })
            .map(|r| self.worth(account, r))
            .unwrap_or_default()
    }

    async fn live(&self, account: &Account) -> Worth {
        if !account.is_live() {
            return Worth::default();
        }
        let v =
            valuation::valuation_from_batch(self.prices, account, &self.batch, self.today).await;
        Worth {
            value: v.live_eur,
            cost: if has_cost(account.account_type) {
                v.invested_eur
            } else {
                v.live_eur
            },
        }
    }

    /// What the account held on `from`, and whether its first record is later than that. An account
    /// seen first during the period was worth its first record, unless it began in between.
    fn opening(&self, account: &Account, live: Worth) -> (Worth, bool) {
        if let Some(worth) = self.record(account, self.from) {
            return (worth, false);
        }
        if self.began(account) {
            return (Worth::default(), false);
        }
        let first = self
            .records
            .get(&account.id)
            .and_then(|records| records.first())
            .map(|r| self.worth(account, r));
        (first.unwrap_or(live), true)
    }

    /// A loan with a schedule reads it at both ends; another one only has its records.
    async fn loan_move(&self, account: &Account, live: Worth) -> (Move, bool) {
        let debt = self.debt(account).filter(|d| loans::has_schedule(d));
        let Some(debt) = debt else {
            let (start, partial) = self.opening(account, live);
            let drawn = (live.value - start.value).max(Decimal::ZERO);
            return (Move::loan(start.value, drawn, live.value), partial);
        };
        let in_eur = async |amount: Decimal| {
            self.prices
                .to_eur(
                    Some(amount),
                    &account.currency,
                    account.ticker.as_deref(),
                    self.today,
                )
                .await
        };
        let (owed, drawn) = if self.began(account) {
            (Decimal::ZERO, in_eur(debt.borrowed_amount).await)
        } else {
            let owed = loans::compute_remaining_balance(debt, self.from);
            (in_eur(owed).await, Decimal::ZERO)
        };
        (Move::loan(owed, drawn, live.value), false)
    }

    async fn movement(&self, account: &Account, live: Worth) -> (Move, bool) {
        if account.account_type == AccountType::Loan {
            return self.loan_move(account, live).await;
        }
        let (start, partial) = self.opening(account, live);
        let moved = if !account.is_live() {
            Move::closed(start, self.last_held(account))
        } else if account.account_type == AccountType::RealEstate && !start.value.is_zero() {
            // Correcting what a property cost years ago is no money set aside today.
            Move::account(
                start,
                Worth {
                    cost: start.cost,
                    ..live
                },
            )
        } else {
            Move::account(start, live)
        };
        (moved, partial)
    }

    async fn active_loan(
        &self,
        account: &Account,
        live: Worth,
        share: Decimal,
        linked_to_property: bool,
    ) -> Option<ActiveLoan> {
        if live.value <= Decimal::ZERO {
            return None;
        }
        let debt = self.debt(account);
        let scheduled = debt
            .filter(|d| loans::has_schedule(d))
            .map(|d| loans::compute(d, self.today).summary);
        let payment = scheduled
            .as_ref()
            .map(|s| s.monthly_payment)
            .or_else(|| debt.and_then(loans::resolve_monthly_payment))
            .unwrap_or_default();
        let payment = self
            .prices
            .to_eur(
                Some(payment),
                &account.currency,
                account.ticker.as_deref(),
                self.today,
            )
            .await;
        let remaining_months = match &scheduled {
            Some(summary) => Some(summary.remaining_installments),
            // Interest aside: a loan without dates says no more.
            None if payment > Decimal::ZERO => u32::try_from((live.value / payment).ceil()).ok(),
            None => None,
        };
        Some(ActiveLoan {
            account_id: account.id,
            name: account.name.clone(),
            remaining_balance: cents(access::weigh(live.value, share)),
            monthly_payment: cents(access::weigh(payment, share)),
            remaining_months,
            linked_to_property,
            share_percent: share,
        })
    }
}

async fn purchase_dates(
    conn: &mut DbHandle<'_>,
    ids: &[i64],
) -> sqlx::Result<HashMap<i64, NaiveDate>> {
    let rows: Vec<(i64, NaiveDate)> = crate::db::query_as(
        "SELECT account_id, purchase_date FROM real_estate_metadata \
         WHERE account_id = ANY($1) AND purchase_date IS NOT NULL",
    )
    .bind(ids)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().collect())
}

/// The accounts of the net worth in scope, and what each counts for. A pocket is already inside its
/// parent's balance.
async fn accounts_in(
    conn: &mut DbHandle<'_>,
    member_id: i64,
    scope: Scope,
) -> sqlx::Result<(Vec<Account>, HashMap<i64, Decimal>)> {
    let mut accounts = access::readable_accounts(conn, member_id).await?;
    fix_accounts(&mut accounts);
    accounts
        .retain(|a| a.is_displayed() && !a.exclude_from_net_worth && a.parent_account_id.is_none());
    let mut shares = access::shares_for(&mut *conn, &accounts, member_id).await?;
    if scope == Scope::Household {
        for share in shares.values_mut() {
            *share = Decimal::ONE_HUNDRED;
        }
    }
    accounts.retain(|a| shares[&a.id] > Decimal::ZERO);
    Ok((accounts, shares))
}

/// GET /api/wealth/attribution
pub async fn attribution(
    State(state): State<AppState>,
    auth: Auth,
    params: Params,
) -> AppResult<axum::Json<AttributionResponse>> {
    let scope: Scope = params.or_default("scope", Scope::Me)?;
    if scope == Scope::Joint {
        return Err(AppError::BadRequest(
            "The scope of the net worth is me or household".into(),
        ));
    }
    let period: Period = params.or_default("period", Period::Months(12))?;
    let today = state.clock.today();
    let prices = &*state.ledger.prices;
    let mut conn = state.db.pool_handle();

    let (accounts, shares) = accounts_in(&mut conn, auth.member_id, scope).await?;
    let ids: Vec<i64> = accounts.iter().map(|a| a.id).collect();
    let (rows, from) = match period.start(today) {
        Some(from) => {
            let next = from.succ_opt().unwrap_or(from);
            let mut rows = snapshots::latest_before(&mut conn, &ids, next).await?;
            rows.extend(snapshots::forward_fill_data(&mut conn, next, Some(&ids)).await?);
            (rows, from)
        }
        None => {
            let epoch = NaiveDate::from_ymd_opt(1900, 1, 1).unwrap_or(today);
            let rows = snapshots::forward_fill_data(&mut conn, epoch, Some(&ids)).await?;
            let first = rows.iter().map(|r| r.date).min().unwrap_or(today);
            (rows, first)
        }
    };
    let mut records: HashMap<i64, Vec<SnapshotPoint>> = HashMap::new();
    for row in rows {
        records.entry(row.account_id).or_default().push(row);
    }
    let batch = ValuationBatch::load(&mut conn, &accounts).await?;
    valuation::prefetch_batch(prices, &accounts, &batch, today).await;
    let book = Book {
        prices,
        today,
        from,
        batch,
        records,
        purchases: purchase_dates(&mut conn, &ids).await?,
    };

    let is_property = |id: i64| {
        accounts
            .iter()
            .any(|a| a.id == id && a.account_type == AccountType::RealEstate)
    };
    let mut total = Move::default();
    let mut partial_accounts = 0;
    let mut cash = Decimal::ZERO;
    let mut real_estate = Decimal::ZERO;
    let mut active_loans = Vec::new();
    let mut taxed = [
        TaxBucketKind::Cto,
        TaxBucketKind::Pea,
        TaxBucketKind::AssuranceVie,
    ]
    .map(|kind| (kind, Decimal::ZERO, Decimal::ZERO));
    for account in accounts.iter().filter(|a| !a.is_closed_on(from)) {
        let share = shares[&account.id];
        let weigh = |amount: Decimal| access::weigh(amount, share);
        let live = book.live(account).await;
        let (moved, partial) = book.movement(account, live).await;
        partial_accounts += usize::from(partial);
        total.start += weigh(moved.start);
        total.end += weigh(moved.end);
        total.savings += weigh(moved.savings);
        total.principal += weigh(moved.principal);

        let kind = account.account_type;
        if is_cash(kind) {
            cash += weigh(live.value);
        }
        let linked = book
            .debt(account)
            .and_then(|d| d.linked_account_id)
            .is_some_and(is_property);
        if kind == AccountType::RealEstate || linked {
            real_estate += weigh(moved.end);
        }
        if kind == AccountType::Loan {
            active_loans.extend(book.active_loan(account, live, share, linked).await);
        }
        for (_, amount, gain) in taxed.iter_mut().filter(|(k, ..)| *k == tax_bucket(kind)) {
            *amount += weigh(live.value);
            *gain += weigh((live.value - live.cost).max(Decimal::ZERO));
        }
    }

    // Each published part is rounded first and the last one is what is left, so the sum is exact.
    let (start, end) = (cents(total.start), cents(total.end));
    let total_delta = end - start;
    let financial_savings = cents(total.savings);
    let mortgage_principal_paid = cents(total.principal);
    let real_estate_net_equity = cents(real_estate);
    let cash_reserve = cents(cash);

    let mut tax_buckets: Vec<TaxBucket> = taxed
        .into_iter()
        .map(|(kind, amount, gain)| {
            let rate = tax_rate(kind);
            TaxBucket {
                kind,
                amount: cents(amount),
                latent_gain: cents(gain),
                tax_rate_percent: rate,
                latent_tax: cents(access::weigh(gain, rate)),
            }
        })
        .collect();
    let taxed_amount: Decimal = tax_buckets.iter().map(|b| b.amount).sum();
    tax_buckets.push(TaxBucket {
        kind: TaxBucketKind::TaxFree,
        amount: end - taxed_amount,
        latent_gain: Decimal::ZERO,
        tax_rate_percent: Decimal::ZERO,
        latent_tax: Decimal::ZERO,
    });

    let lens = Lens {
        scope,
        ..Lens::default()
    };
    let monthly = History::load(&state, auth.member_id, lens, TRAILING_MONTHS)
        .await?
        .over(TRAILING_MONTHS, |_| true);
    let burn = monthly.expense();

    Ok(axum::Json(AttributionResponse {
        scope,
        from,
        to: today,
        start_net_worth: start,
        end_net_worth: end,
        total_delta,
        financial_savings,
        mortgage_principal_paid,
        market_and_property_effect: total_delta - financial_savings - mortgage_principal_paid,
        partial_accounts,
        liquid_net_worth: end - real_estate_net_equity,
        real_estate_net_equity,
        cash_reserve,
        monthly_burn_rate: burn,
        emergency_fund_months: (burn > Decimal::ZERO)
            .then(|| divide(cash_reserve.max(Decimal::ZERO), burn, 1, HALF_UP)),
        trailing_months: monthly.months,
        trailing_annual_expenses: burn * Decimal::from(12),
        trailing_monthly_savings: monthly.income() - burn,
        active_loans,
        tax_buckets,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(v: i64) -> Decimal {
        Decimal::from(v)
    }

    fn worth(value: i64, cost: i64) -> Worth {
        Worth {
            value: d(value),
            cost: d(cost),
        }
    }

    /// What none of the named parts explains.
    fn effect(moves: &[Move]) -> Decimal {
        moves
            .iter()
            .map(|m| m.end - m.start - m.savings - m.principal)
            .sum()
    }

    #[test]
    fn buying_a_property_on_credit_is_no_saving_and_costs_only_the_fees() {
        let moves = [
            // 35 down, 200 borrowed, for a property worth 220 that cost 235 with its fees.
            Move::account(worth(50, 50), worth(15, 15)),
            Move::loan(d(0), d(200), d(195)),
            Move::account(worth(0, 0), worth(220, 235)),
        ];
        assert_eq!(moves.iter().map(|m| m.savings).sum::<Decimal>(), d(0));
        assert_eq!(moves[1].principal, d(5));
        assert_eq!(effect(&moves), d(-15));
    }

    #[test]
    fn closing_an_account_only_moves_its_money() {
        // Opened the period at 120 for 100 paid in, 10 more paid in, worth 140 when it closed.
        let moves = [
            Move::closed(worth(120, 100), worth(140, 110)),
            Move::account(worth(0, 0), worth(140, 140)),
        ];
        assert_eq!(moves.iter().map(|m| m.savings).sum::<Decimal>(), d(10));
        assert_eq!(effect(&moves), d(10));
    }

    #[test]
    fn a_loan_never_leaves_a_market_effect() {
        for (owed, drawn, owes) in [(100, 0, 90), (100, 0, 0), (100, 20, 120), (0, 50, 50)] {
            assert_eq!(effect(&[Move::loan(d(owed), d(drawn), d(owes))]), d(0));
        }
    }

    #[test]
    fn a_period_starts_at_the_close_of_the_day_before_it() {
        let today = NaiveDate::from_ymd_opt(2026, 3, 31).unwrap();
        let start = |period: &str| period.parse::<Period>().unwrap().start(today);
        assert_eq!(start("1m"), NaiveDate::from_ymd_opt(2026, 2, 28));
        assert_eq!(start("YTD"), NaiveDate::from_ymd_opt(2025, 12, 31));
        assert_eq!(start("all"), None);
        assert!("2w".parse::<Period>().is_err());
    }

    #[test]
    fn tax_buckets_separate_cto_pea_and_assurance_vie_at_2026_rates() {
        assert_eq!(tax_bucket(AccountType::CompteTitres), TaxBucketKind::Cto);
        assert_eq!(tax_bucket(AccountType::Crypto), TaxBucketKind::Cto);
        assert_eq!(tax_bucket(AccountType::Pea), TaxBucketKind::Pea);
        assert_eq!(tax_bucket(AccountType::Per), TaxBucketKind::Pea);
        assert_eq!(tax_bucket(AccountType::EmployeeSavings), TaxBucketKind::Pea);
        assert_eq!(
            tax_bucket(AccountType::AssuranceVie),
            TaxBucketKind::AssuranceVie
        );
        assert_eq!(tax_bucket(AccountType::LivretA), TaxBucketKind::TaxFree);

        assert_eq!(tax_rate(TaxBucketKind::Cto).to_string(), "31.4");
        assert_eq!(tax_rate(TaxBucketKind::Pea).to_string(), "18.6");
        assert_eq!(tax_rate(TaxBucketKind::AssuranceVie).to_string(), "17.2");
        assert_eq!(tax_rate(TaxBucketKind::TaxFree), Decimal::ZERO);
    }
}
