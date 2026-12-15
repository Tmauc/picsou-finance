//! Monthly averages over the last complete pay cycles, the ground of every budget projection.

use std::collections::HashMap;

use rust_decimal::Decimal;

use super::cycle::{self, CycleRange};
use super::flow::{Settled, Sides};
use super::lens::Lens;
use super::repo::{self, Movement, Refs, Selection};
use super::settings;
use crate::AppState;
use crate::error::AppResult;
use crate::ledger::decimal::{HALF_UP, divide};

/// The movements of the complete cycles before the current one, transfers left out.
pub(super) struct History {
    /// Newest first. A cycle older than the first transaction is no month without spending: it
    /// is not there.
    cycles: Vec<CycleRange>,
    rows: Vec<Movement>,
    refs: Refs,
}

impl History {
    pub async fn load(
        state: &AppState,
        member_id: i64,
        lens: Lens,
        months: usize,
    ) -> AppResult<Self> {
        let day = settings::cycle_start_day(&state.db, member_id).await?;
        let earliest = repo::earliest_transaction_date(&state.db, member_id, lens).await?;
        let cycles = cycle::complete_since(earliest, state.clock.today(), day, months);
        let (rows, refs) = match (cycles.last(), cycles.first()) {
            (Some(oldest), Some(newest)) => {
                let (from, to) = (oldest.start, newest.end);
                repo::movements(state, member_id, lens, from, to, Selection::All).await?
            }
            _ => (Vec::new(), Refs::empty()),
        };
        Ok(Self { cycles, rows, refs })
    }

    fn rows_of(&self, months: usize) -> impl Iterator<Item = &Movement> {
        let from = months
            .min(self.cycles.len())
            .checked_sub(1)
            .and_then(|i| self.cycles.get(i))
            .map(|oldest| oldest.start);
        self.rows.iter().filter(move |tx| {
            from.is_some_and(|from| tx.date >= from)
                && self.refs.accounts.contains_key(&tx.account_id)
        })
    }

    /// The transfers of the last `months` cycles over the rows `keep` takes, in less out.
    pub fn transferred(&self, months: usize, keep: impl Fn(&Movement) -> bool) -> Decimal {
        self.rows_of(months)
            .filter(|tx| tx.is_transfer(&self.refs) && keep(tx))
            .map(|tx| tx.amount)
            .sum()
    }

    /// The transfers the accounts `receives` takes got from outside over the last `months` cycles.
    /// One that left another of the `keep` rows' accounts within three days only moved money around.
    pub fn funded(
        &self,
        months: usize,
        keep: impl Fn(&Movement) -> bool,
        receives: impl Fn(i64) -> bool,
    ) -> Decimal {
        let (received, mut sent): (Vec<_>, Vec<_>) = self
            .rows_of(months)
            .filter(|tx| tx.is_transfer(&self.refs) && keep(tx))
            .partition(|tx| tx.amount > Decimal::ZERO);
        received
            .into_iter()
            .filter(|tx| receives(tx.account_id))
            .filter(|tx| {
                let origin = sent.iter().position(|out| {
                    out.account_id != tx.account_id
                        && out.amount + tx.amount == Decimal::ZERO
                        && (out.date - tx.date).num_days().abs() <= 3
                });
                origin.map(|i| sent.swap_remove(i)).is_none()
            })
            .map(|tx| tx.amount)
            .sum()
    }

    /// The income and spending rows of the last `months` cycles that `keep` takes.
    pub fn settled(
        &self,
        months: usize,
        keep: impl Fn(&Movement) -> bool,
    ) -> impl Iterator<Item = &Movement> {
        self.rows_of(months)
            .filter(move |tx| !tx.is_transfer(&self.refs) && keep(tx))
    }

    /// Income and spending of the last `months` cycles, over the rows `keep` takes.
    pub fn over(&self, months: usize, keep: impl Fn(&Movement) -> bool) -> Monthly {
        let mut sides = Sides::default();
        for tx in self.settled(months, keep) {
            sides.add(tx, &self.refs);
        }
        Monthly {
            months: months.min(self.cycles.len()),
            totals: sides.settle(),
        }
    }

    pub fn refs(&self) -> &Refs {
        &self.refs
    }
}

/// A total over `months` cycles, per month.
pub(super) fn per_month(total: Decimal, months: usize) -> Decimal {
    if months == 0 {
        return Decimal::ZERO;
    }
    divide(total, Decimal::from(months), 2, HALF_UP)
}

/// Totals over `months` cycles, read per month.
pub(super) struct Monthly {
    pub months: usize,
    pub totals: Settled,
}

impl Monthly {
    pub fn average(&self, total: Decimal) -> Decimal {
        per_month(total, self.months)
    }

    pub fn income(&self) -> Decimal {
        self.average(self.totals.total_income)
    }

    pub fn expense(&self) -> Decimal {
        self.average(self.totals.total_expense)
    }
}

/// The transactions that paid a series: transaction id to series id.
pub(super) type PaidBy = HashMap<i64, i64>;
