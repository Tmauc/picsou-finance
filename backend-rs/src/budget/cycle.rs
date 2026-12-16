//! BudgetCycle: the payday budget cycle, from cycleStartDay of one month to the day before it
//! in the next (the calendar month when the day is 1), and the CYCLE / YTD period ranges.

use std::str::FromStr;

use chrono::{Datelike, Months, NaiveDate};
use serde::Serialize;

/// Inclusive [start, end] of one cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CycleRange {
    pub start: NaiveDate,
    pub end: NaiveDate,
}

impl CycleRange {
    pub fn contains(&self, date: NaiveDate) -> bool {
        date >= self.start && date <= self.end
    }
}

fn with_day(date: NaiveDate, day: u32) -> NaiveDate {
    date.with_day(day).unwrap_or(date)
}

/// The cycle containing date. cycle_start_day is 1 to 28, which the settings validation and the
/// column's check constraint guarantee.
pub fn cycle_for(date: NaiveDate, cycle_start_day: u32) -> CycleRange {
    assert!(
        (1..=28).contains(&cycle_start_day),
        "cycleStartDay must be between 1 and 28, was {cycle_start_day}"
    );
    let start = if date.day() >= cycle_start_day {
        with_day(date, cycle_start_day)
    } else {
        with_day(
            date.checked_sub_months(Months::new(1)).unwrap_or(date),
            cycle_start_day,
        )
    };
    let end = start
        .checked_add_months(Months::new(1))
        .and_then(|d| d.pred_opt())
        .unwrap_or(start);
    CycleRange { start, end }
}

/// The day the member's cycles start, and how many days early a salary may land and still count
/// in the cycle it pays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Payday {
    pub start_day: u32,
    pub snap_days: u32,
}

impl Payday {
    /// The day a salary counts on. A payday on a weekend or a holiday lands a few days early, just
    /// before the cycle it pays, which would leave one cycle with two salaries and the next with
    /// none: it counts on the first day of that next cycle. Calendar months are no payday cycle
    /// and never move one.
    pub fn salary_day(self, date: NaiveDate) -> NaiveDate {
        if self.start_day == 1 {
            return date;
        }
        match cycle_for(date, self.start_day).end.succ_opt() {
            Some(next) if (next - date).num_days() <= i64::from(self.snap_days) => next,
            _ => date,
        }
    }

    /// Whether [from, to] is made of whole cycles: only those can trade a salary with the cycle
    /// next to them.
    pub fn whole_cycles(self, from: NaiveDate, to: NaiveDate) -> bool {
        cycle_for(from, self.start_day).start == from && cycle_for(to, self.start_day).end == to
    }
}

/// The last `months` cycles complete before `today`, newest first, none older than the one
/// holding `first`: what precedes the first movement is no month without spending.
pub fn complete_since(
    first: Option<NaiveDate>,
    today: NaiveDate,
    cycle_start_day: u32,
    months: usize,
) -> Vec<CycleRange> {
    let mut cycles: Vec<CycleRange> = Vec::with_capacity(months);
    let mut start = cycle_for(today, cycle_start_day).start;
    while cycles.len() < months {
        let Some(end) = start.pred_opt() else { break };
        if first.is_none_or(|first| end < first) {
            break;
        }
        let cycle = cycle_for(end, cycle_start_day);
        start = cycle.start;
        cycles.push(cycle);
    }
    cycles
}

/// Every cycle overlapping [from, to], oldest first.
pub fn cycles_between(from: NaiveDate, to: NaiveDate, cycle_start_day: u32) -> Vec<CycleRange> {
    let mut cycles = Vec::new();
    let mut cursor = cycle_for(from, cycle_start_day);
    while cursor.start <= to {
        cycles.push(cursor);
        match cursor.end.succ_opt() {
            Some(next) => cursor = cycle_for(next, cycle_start_day),
            None => break,
        }
    }
    cycles
}

/// Fallback start date for `ALL` when the member has no transactions yet.
pub fn epoch_fallback() -> NaiveDate {
    NaiveDate::from_ymd_opt(1970, 1, 1).expect("valid unix epoch date")
}

/// CashflowPeriod: current payday cycle, year to date, all time, or a custom date range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CashflowPeriod {
    Cycle,
    Ytd,
    All,
    Custom,
}

impl FromStr for CashflowPeriod {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, ()> {
        match value.trim().to_ascii_uppercase().as_str() {
            "CYCLE" => Ok(Self::Cycle),
            "YTD" => Ok(Self::Ytd),
            "ALL" => Ok(Self::All),
            "CUSTOM" => Ok(Self::Custom),
            _ => Err(()),
        }
    }
}

/// The [from, to] span of a period anchored on today.
pub fn range(
    period: CashflowPeriod,
    today: NaiveDate,
    cycle_start_day: u32,
) -> (NaiveDate, NaiveDate) {
    match period {
        CashflowPeriod::Ytd => (today.with_ordinal(1).unwrap_or(today), today),
        CashflowPeriod::Cycle => {
            let cycle = cycle_for(today, cycle_start_day);
            (cycle.start, cycle.end)
        }
        CashflowPeriod::All => (epoch_fallback(), today),
        CashflowPeriod::Custom => (today, today),
    }
}

/// The [from, to] span for `ALL` given the member's earliest transaction date.
pub fn all_time_range(earliest: Option<NaiveDate>, today: NaiveDate) -> (NaiveDate, NaiveDate) {
    let from = earliest.unwrap_or_else(epoch_fallback).min(today);
    (from, today)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    #[test]
    fn calendar_month_when_start_day_is_one() {
        let c = cycle_for(d("2026-02-14"), 1);
        assert_eq!((c.start, c.end), (d("2026-02-01"), d("2026-02-28")));
    }

    #[test]
    fn payday_cycle_mid_month_and_before_start_rolls_back() {
        let c = cycle_for(d("2026-03-27"), 25);
        assert_eq!((c.start, c.end), (d("2026-03-25"), d("2026-04-24")));
        let c = cycle_for(d("2026-03-10"), 25);
        assert_eq!((c.start, c.end), (d("2026-02-25"), d("2026-03-24")));
        let c = cycle_for(d("2026-03-25"), 25);
        assert_eq!(c.start, d("2026-03-25"));
    }

    #[test]
    fn rolls_back_over_the_year_boundary() {
        let c = cycle_for(d("2026-01-05"), 15);
        assert_eq!((c.start, c.end), (d("2025-12-15"), d("2026-01-14")));
        assert!(c.contains(d("2025-12-15")) && c.contains(d("2026-01-14")));
        assert!(!c.contains(d("2026-01-15")));
    }

    #[test]
    #[should_panic(expected = "cycleStartDay must be between 1 and 28")]
    fn rejects_out_of_range_start_day() {
        cycle_for(d("2026-01-05"), 29);
    }

    #[test]
    fn an_early_salary_counts_in_the_cycle_it_pays() {
        let payday = |start_day, snap_days| Payday {
            start_day,
            snap_days,
        };
        // 27 June 2026 is a Saturday: the bank pays on the Friday, or earlier.
        assert_eq!(payday(27, 3).salary_day(d("2026-06-26")), d("2026-06-27"));
        assert_eq!(payday(27, 3).salary_day(d("2026-06-24")), d("2026-06-27"));
        assert_eq!(payday(27, 3).salary_day(d("2026-06-23")), d("2026-06-23"));
        assert_eq!(payday(27, 3).salary_day(d("2026-06-27")), d("2026-06-27"));
        assert_eq!(payday(27, 0).salary_day(d("2026-06-26")), d("2026-06-26"));
        assert_eq!(payday(2, 3).salary_day(d("2026-12-31")), d("2027-01-02"));
        assert_eq!(payday(1, 3).salary_day(d("2026-06-30")), d("2026-06-30"));
        assert!(payday(27, 3).whole_cycles(d("2026-05-27"), d("2026-07-26")));
        assert!(!payday(27, 3).whole_cycles(d("2026-01-01"), d("2026-07-26")));
    }

    #[test]
    fn cycles_between_enumerates_inclusive() {
        let cycles = cycles_between(d("2026-01-10"), d("2026-03-02"), 1);
        let starts: Vec<_> = cycles.iter().map(|c| c.start).collect();
        assert_eq!(
            starts,
            vec![d("2026-01-01"), d("2026-02-01"), d("2026-03-01")]
        );
    }

    #[test]
    fn parses_all_and_custom_case_insensitively_and_computes_all_time_range() {
        assert_eq!("ALL".parse::<CashflowPeriod>(), Ok(CashflowPeriod::All));
        assert_eq!("all".parse::<CashflowPeriod>(), Ok(CashflowPeriod::All));
        assert_eq!(
            "custom".parse::<CashflowPeriod>(),
            Ok(CashflowPeriod::Custom)
        );
        assert_eq!("ytd".parse::<CashflowPeriod>(), Ok(CashflowPeriod::Ytd));
        assert_eq!("cycle".parse::<CashflowPeriod>(), Ok(CashflowPeriod::Cycle));
        assert!("bogus".parse::<CashflowPeriod>().is_err());

        assert_eq!(
            all_time_range(Some(d("2023-05-10")), d("2026-01-15")),
            (d("2023-05-10"), d("2026-01-15"))
        );
        assert_eq!(
            all_time_range(None, d("2026-01-15")),
            (d("1970-01-01"), d("2026-01-15"))
        );
        // Earliest date in the future is clamped to today so from <= to always holds.
        assert_eq!(
            all_time_range(Some(d("2027-01-01")), d("2026-01-15")),
            (d("2026-01-15"), d("2026-01-15"))
        );
    }
}
