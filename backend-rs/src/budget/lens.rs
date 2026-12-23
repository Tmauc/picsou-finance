//! The perimeter a budget view reads: the member's own part of everything (the default), the
//! shared pot alone at 100%, or the whole household at 100%.
//!
//! Every perimeter stays inside [`access::readable_accounts`]: "household" never reaches the
//! accounts another member only shares as a balance, whose transactions are theirs.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::repo::{amount_in_eur, effective_share, weigh_eur};
use crate::AppState;
use crate::connectors::tricount::{cash, swile};
use crate::db::Db;
use crate::ledger::access;
use crate::ledger::category_bridge::CategoryBridge;
use crate::ledger::model::Account;
use crate::ledger::prices::PriceRead;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// Each row for the member's share: the row's own override, else the account's split.
    #[default]
    Me,
    /// The co-owned accounts and the Tricount co-payer accounts, at 100%.
    Joint,
    /// Every account the member can read, at 100%.
    Household,
}

impl Scope {
    pub const ALL: [Self; 3] = [Self::Me, Self::Joint, Self::Household];

    /// The name in a query string and in the `budget.scope` column.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Me => "me",
            Self::Joint => "joint",
            Self::Household => "household",
        }
    }
}

impl FromStr for Scope {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, ()> {
        Self::ALL
            .into_iter()
            .find(|scope| value.eq_ignore_ascii_case(scope.as_str()))
            .ok_or(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lens {
    pub scope: Scope,
    /// Whether accounts left out of the net worth (meal vouchers, Tricount) count.
    pub off_net_worth: bool,
}

impl Default for Lens {
    fn default() -> Self {
        Self {
            scope: Scope::Me,
            off_net_worth: true,
        }
    }
}

/// The virtual accounts holding what a Tricount co-payer paid. They hold no money.
pub(super) async fn co_payer_accounts(db: &Db, member_id: i64) -> sqlx::Result<HashSet<i64>> {
    let ids: Vec<i64> = crate::db::query_scalar(
        "SELECT budget_account_id FROM tricount_connection \
         WHERE member_id = $1 AND budget_account_id IS NOT NULL",
    )
    .bind(member_id)
    .fetch_all(db)
    .await?;
    Ok(ids.into_iter().collect())
}

/// The visible accounts a lens reads (closed ones included, for their history), and how much of each row counts.
pub(super) struct Perimeter {
    scope: Scope,
    pub accounts: Vec<Account>,
    /// The share each of those accounts counts for, by account id.
    pub shares: HashMap<i64, Decimal>,
    /// What the other payer really paid, by transaction id: the co-payer account stores only the
    /// member's part of it. Empty in the member's own view.
    co_payer_totals: HashMap<i64, (Decimal, String)>,
    /// What a linked Swile complement really cost, by transaction id (see `tricount::swile`).
    complements: HashMap<i64, Decimal>,
}

impl Perimeter {
    pub async fn load(db: &Db, member_id: i64, lens: Lens) -> sqlx::Result<Self> {
        let mut conn = db.pool_handle();
        let mut accounts = access::readable_accounts(&mut conn, member_id).await?;
        // The cash wallet counts whatever the switch says: its withdrawals left the bank.
        accounts.retain(|a| {
            a.is_displayed()
                && (lens.off_net_worth || !a.exclude_from_net_worth || cash::is_wallet(a))
        });
        let mut shares = access::shares_for(&mut conn, &accounts, member_id).await?;
        let mut co_payer_totals = HashMap::new();
        match lens.scope {
            Scope::Me => accounts.retain(|a| shares[&a.id] > Decimal::ZERO),
            Scope::Joint => {
                let ids: Vec<i64> = accounts.iter().map(|a| a.id).collect();
                let mut joint = co_payer_accounts(db, member_id).await?;
                let mut seen = HashSet::new();
                for row in access::ownerships_of_accounts(&mut conn, &ids).await? {
                    if !seen.insert(row.account_id) || row.share_percent < Decimal::ONE_HUNDRED {
                        joint.insert(row.account_id);
                    }
                }
                accounts.retain(|a| joint.contains(&a.id));
            }
            Scope::Household => {}
        }
        shares.retain(|id, _| accounts.iter().any(|a| a.id == *id));
        if lens.scope != Scope::Me {
            for share in shares.values_mut() {
                *share = Decimal::ONE_HUNDRED;
            }
            let rows: Vec<(i64, Decimal, String)> = crate::db::query_as(
                "SELECT e.matched_transaction_id, e.total_amount, e.currency FROM tricount_entry e \
                 JOIN tricount_connection c ON c.id = e.connection_id \
                 WHERE c.member_id = $1 AND e.match_status = 'IMPORTED_CO_PAYER' \
                 AND e.matched_transaction_id IS NOT NULL",
            )
            .bind(member_id)
            .fetch_all(&mut conn)
            .await?;
            co_payer_totals = rows
                .into_iter()
                .map(|(id, total, currency)| (id, (total, currency)))
                .collect();
        }
        let ids: Vec<i64> = accounts.iter().map(|a| a.id).collect();
        let complements = swile::budget_amounts(db, &ids).await?;
        Ok(Self {
            complements,
            scope: lens.scope,
            accounts,
            shares,
            co_payer_totals,
        })
    }

    /// The reader's categories for the rows of these accounts.
    pub async fn categories(
        &self,
        state: &AppState,
        member_id: i64,
    ) -> sqlx::Result<CategoryBridge> {
        let owners = self.accounts.iter().map(|a| a.member_id);
        CategoryBridge::load(&state.db, member_id, owners, state.clock.now()).await
    }

    pub fn account_ids(&self) -> Vec<i64> {
        self.accounts.iter().map(|a| a.id).collect()
    }

    /// The share a row counts for: its own override only speaks for the member's part.
    pub fn share(&self, account_id: i64, row_share: Option<Decimal>) -> Decimal {
        let account_share = self.shares.get(&account_id).copied().unwrap_or_default();
        match self.scope {
            Scope::Me => effective_share(row_share, account_share),
            Scope::Joint | Scope::Household => account_share,
        }
    }

    /// The amount a row counts with, in its own currency.
    pub fn counted(&self, id: i64, amount: Decimal) -> Decimal {
        self.complements.get(&id).copied().unwrap_or(amount)
    }

    /// What a row counts for, in euros.
    pub async fn weigh(
        &self,
        prices: &dyn PriceRead,
        today: NaiveDate,
        row: RowAmount<'_>,
    ) -> Decimal {
        let (amount, currency) = match self.co_payer_totals.get(&row.id) {
            Some((total, currency)) => (super::jdec::negate(*total), currency.as_str()),
            None => (self.counted(row.id, row.amount), row.currency),
        };
        // Convert before aggregation. Rounding a whole currency subtotal can change cents.
        let eur = amount_in_eur(prices, today, amount, currency).await;
        weigh_eur(eur, self.share(row.account_id, row.personal_share))
    }
}

/// The columns that decide what a row counts for.
pub(super) struct RowAmount<'a> {
    pub id: i64,
    pub account_id: i64,
    pub amount: Decimal,
    pub currency: &'a str,
    pub personal_share: Option<Decimal>,
}
