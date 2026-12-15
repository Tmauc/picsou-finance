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
        let mut cycles: Vec<CycleRange> = Vec::with_capacity(months);
        let mut start = cycle::cycle_for(state.clock.today(), day).start;
        while cycles.len() < months {
            let Some(end) = start.pred_opt() else { break };
            if earliest.is_none_or(|first| end < first) {
                break;
            }
            let cycle = cycle::cycle_for(end, day);
            start = cycle.start;
            cycles.push(cycle);
        }
        let (rows, refs) = match (cycles.last(), cycles.first()) {
            (Some(oldest), Some(newest)) => {
                let (from, to) = (oldest.start, newest.end);
                repo::movements(state, member_id, lens, from, to, Selection::All).await?
            }
            _ => (Vec::new(), Refs::empty()),
        };
        Ok(Self { cycles, rows, refs })
    }

    /// Income and spending of the last `months` cycles, over the rows `keep` takes.
    pub fn over(&self, months: usize, keep: impl Fn(&Movement) -> bool) -> Monthly {
        let covered = months.min(self.cycles.len());
        let mut sides = Sides::default();
        if let Some(oldest) = covered.checked_sub(1).and_then(|i| self.cycles.get(i)) {
            for tx in self.rows.iter().filter(|tx| {
                tx.date >= oldest.start
                    && self.refs.accounts.contains_key(&tx.account_id)
                    && !tx.is_transfer(&self.refs)
                    && keep(tx)
            }) {
                sides.add(tx, &self.refs);
            }
        }
        Monthly {
            months: covered,
            totals: sides.settle(),
        }
    }

    pub fn refs(&self) -> &Refs {
        &self.refs
    }
}

/// Totals over `months` cycles, read per month.
pub(super) struct Monthly {
    pub months: usize,
    pub totals: Settled,
}

impl Monthly {
    pub fn average(&self, total: Decimal) -> Decimal {
        if self.months == 0 {
            return Decimal::ZERO;
        }
        divide(total, Decimal::from(self.months), 2, HALF_UP)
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
