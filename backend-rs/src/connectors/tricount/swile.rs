//! The Swile complement on a bank card. Swile takes 50.00 from the linked card, then cancels what
//! it did not need: what the pair really cost is the charge less the cancellation. The pairs are read
//! from the bank rows, which are never rewritten.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{Days, NaiveDate};
use rust_decimal::Decimal;

use crate::db::{self, Db, DbExec, DbFromRow};

use super::matching::normalize_text;

const CHARGE_LABEL: &str = "transaction carte swile";
const CANCEL_PREFIX: &str = "annulation de la transaction carte du ";
/// How long before the day of its cancellation a charge can be booked.
const DAYS_BEFORE: u64 = 5;
/// How long after that day it can still be booked.
const DAYS_AFTER: u64 = 1;

#[derive(Debug, Clone, DbFromRow)]
pub struct Movement {
    pub id: i64,
    pub account_id: i64,
    pub date: NaiveDate,
    pub description: String,
    pub amount: Decimal,
    /// The Tricount entry it is linked to.
    pub entry_id: Option<i64>,
}

/// A charge and its cancellation, both amounts positive, in the account's currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Complement {
    pub charge_id: i64,
    pub refund_id: i64,
    pub charge: Decimal,
    pub refund: Decimal,
}

impl Complement {
    pub fn net(&self) -> Decimal {
        self.charge - self.refund
    }

    pub fn holds(&self, tx_id: i64) -> bool {
        self.charge_id == tx_id || self.refund_id == tx_id
    }
}

/// The day of the cancellation, as its label names it: not the day of the charge.
fn cancellation_date(label: &str) -> Option<NaiveDate> {
    let rest = label.strip_prefix(CANCEL_PREFIX)?.strip_suffix(" swile")?;
    let mut parts = rest.split(' ').map(|p| p.parse::<u32>().ok());
    let (day, month, year) = (parts.next()??, parts.next()??, parts.next()??);
    NaiveDate::from_ymd_opt(i32::try_from(year).ok()?, month, day)
}

/// The pairs of these rows. Two rows linked to one entry and fitting each other stay a pair, so that
/// a charge booked later cannot take the cancellation away from them; the others are paired next.
pub fn pair(rows: &[Movement]) -> Vec<Complement> {
    let mut entries: BTreeMap<i64, Vec<&Movement>> = BTreeMap::new();
    for row in rows {
        if let Some(entry) = row.entry_id {
            entries.entry(entry).or_default().push(row);
        }
    }
    let mut pairs: Vec<Complement> = entries.values().flat_map(|e| match_rows(e)).collect();
    let rest: Vec<&Movement> = rows
        .iter()
        .filter(|row| !pairs.iter().any(|p| p.holds(row.id)))
        .collect();
    pairs.extend(match_rows(&rest));
    pairs
}

/// One cancellation for one charge of the same account, at most as large as it. In the order of the
/// days they name, each takes the latest free charge booked from 5 days before that day to 1 day
/// after, and never after the cancellation itself: the latest, so that a charge Swile never
/// cancelled does not shift the pairs that follow. Free charges of one day with different amounts
/// cannot be told apart: they stay unpaired.
fn match_rows(rows: &[&Movement]) -> Vec<Complement> {
    let mut charges: Vec<&Movement> = Vec::new();
    let mut refunds: Vec<(NaiveDate, &Movement)> = Vec::new();
    for row in rows {
        let label = normalize_text(&row.description);
        if row.amount.is_sign_negative() && label == CHARGE_LABEL {
            charges.push(row);
        } else if row.amount > Decimal::ZERO
            && let Some(named) = cancellation_date(&label)
        {
            refunds.push((named, row));
        }
    }
    refunds.sort_by_key(|(named, r)| (*named, r.date, r.id));
    // The latest day first, and within a day the lowest id.
    charges.sort_by_key(|c| (std::cmp::Reverse(c.date), c.id));

    let mut used: HashSet<i64> = HashSet::new();
    let mut pairs = Vec::new();
    for (named, refund) in refunds {
        let earliest = named.checked_sub_days(Days::new(DAYS_BEFORE));
        let latest = named
            .checked_add_days(Days::new(DAYS_AFTER))
            .map_or(refund.date, |l| l.min(refund.date));
        let open: Vec<&&Movement> = charges
            .iter()
            .filter(|c| c.account_id == refund.account_id && !used.contains(&c.id))
            .filter(|c| -c.amount >= refund.amount && c.date <= latest)
            .filter(|c| earliest.is_none_or(|e| c.date >= e))
            .collect();
        let Some(first) = open.first() else {
            continue;
        };
        let same_day = open.iter().take_while(|c| c.date == first.date);
        if same_day.clone().any(|c| c.amount != first.amount) {
            used.extend(same_day.map(|c| c.id));
            continue;
        }
        used.insert(first.id);
        pairs.push(Complement {
            charge_id: first.id,
            refund_id: refund.id,
            charge: -first.amount,
            refund: refund.amount,
        });
    }
    pairs
}

/// The pairs of these accounts.
pub async fn pairs_of_accounts(
    db: impl DbExec<'_>,
    account_ids: &[i64],
) -> sqlx::Result<Vec<Complement>> {
    let rows: Vec<Movement> = db::query_as(
        "SELECT t.id, t.account_id, t.date, t.description, t.amount, \
         (SELECT MIN(l.entry_id) FROM tricount_entry_transaction l \
          WHERE l.transaction_id = t.id) AS entry_id \
         FROM \"transaction\" t \
         WHERE t.account_id = ANY($1) AND LOWER(t.description) LIKE '%swile%'",
    )
    .bind(account_ids)
    .fetch_all(db)
    .await?;
    Ok(pair(&rows))
}

/// What a linked pair counts for in the budget, by transaction: the net on the charge, nothing on
/// the cancellation. A pair linked to no Tricount entry counts as the bank shows it.
pub async fn budget_amounts(db: &Db, account_ids: &[i64]) -> sqlx::Result<HashMap<i64, Decimal>> {
    let pairs = pairs_of_accounts(db, account_ids).await?;
    let ids: Vec<i64> = pairs
        .iter()
        .flat_map(|p| [p.charge_id, p.refund_id])
        .collect();
    let linked: Vec<(i64, i64)> = db::query_as(
        "SELECT transaction_id, entry_id FROM tricount_entry_transaction \
         WHERE transaction_id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(db)
    .await?;
    // A shared payment has a link per expense.
    let links: HashSet<(i64, i64)> = linked.iter().copied().collect();
    Ok(pairs
        .into_iter()
        .filter(|p| {
            linked
                .iter()
                .any(|(tx, entry)| *tx == p.charge_id && links.contains(&(p.refund_id, *entry)))
        })
        .flat_map(|p| [(p.charge_id, -p.net()), (p.refund_id, Decimal::ZERO)])
        .collect())
}

#[derive(DbFromRow)]
struct CategorizedLeg {
    id: i64,
    account_id: i64,
    category_id: Option<i64>,
    category_manual: bool,
    category_kind: Option<String>,
}

/// Gives the charge of each linked pair the category of the purchase it completes, that of the
/// first other leg that is no transfer, unless the member chose one. The link keeps the category
/// it replaces.
pub async fn take_purchase_category(
    tx: &mut crate::db::DbTx<'_>,
    tx_ids: &[i64],
) -> sqlx::Result<()> {
    let legs: Vec<CategorizedLeg> = db::query_as(
        "SELECT t.id, t.account_id, t.category_id, t.category_manual, \
         CAST(c.kind AS TEXT) AS category_kind FROM \"transaction\" t \
         LEFT JOIN category c ON c.id = t.category_id WHERE t.id = ANY($1) ORDER BY t.id",
    )
    .bind(tx_ids)
    .fetch_all(&mut *tx)
    .await?;
    let account_ids: Vec<i64> = legs.iter().map(|l| l.account_id).collect();
    let mut pairs = pairs_of_accounts(&mut *tx, &account_ids).await?;
    pairs.retain(|p| tx_ids.contains(&p.charge_id) && tx_ids.contains(&p.refund_id));
    let Some(category) = legs
        .iter()
        .filter(|l| !pairs.iter().any(|p| p.holds(l.id)))
        .filter(|l| l.category_kind.as_deref() != Some("TRANSFER"))
        .find_map(|l| l.category_id)
    else {
        return Ok(());
    };
    for charge in legs.iter().filter(|l| {
        !l.category_manual
            && l.category_id != Some(category)
            && pairs.iter().any(|p| p.charge_id == l.id)
    }) {
        db::query(
            "UPDATE tricount_entry_transaction SET category_taken = true, category_before = $2 \
             WHERE transaction_id = $1 AND category_taken = false",
        )
        .bind(charge.id)
        .bind(charge.category_id)
        .execute(&mut *tx)
        .await?;
        db::query("UPDATE \"transaction\" SET category_id = $2 WHERE id = $1")
            .bind(charge.id)
            .bind(category)
            .execute(&mut *tx)
            .await?;
    }
    Ok(())
}

/// Puts back what [`take_purchase_category`] replaced, before the links go. A category the member
/// chose since stays.
pub async fn give_category_back(tx: &mut crate::db::DbTx<'_>, tx_ids: &[i64]) -> sqlx::Result<()> {
    db::query(
        "UPDATE \"transaction\" SET category_id = (SELECT l.category_before \
         FROM tricount_entry_transaction l WHERE l.transaction_id = \"transaction\".id \
         AND l.category_taken = true ORDER BY l.entry_id LIMIT 1) \
         WHERE id = ANY($1) AND category_manual = false AND id IN \
         (SELECT transaction_id FROM tricount_entry_transaction WHERE category_taken = true)",
    )
    .bind(tx_ids)
    .execute(&mut *tx)
    .await?;
    db::query(
        "UPDATE tricount_entry_transaction SET category_taken = false, category_before = NULL \
         WHERE transaction_id = ANY($1)",
    )
    .bind(tx_ids)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: i64, day: u32, amount: i64, named: Option<u32>) -> Movement {
        Movement {
            id,
            account_id: 1,
            date: NaiveDate::from_ymd_opt(2025, 3, day).unwrap(),
            description: named.map_or("Transaction carte : Swile".to_owned(), |d| {
                format!("Annulation de la transaction carte du {d:02}/03/2025 : Swile")
            }),
            amount: Decimal::from(amount),
            entry_id: None,
        }
    }

    fn ids(rows: &[Movement]) -> Vec<(i64, i64)> {
        pair(rows)
            .iter()
            .map(|p| (p.charge_id, p.refund_id))
            .collect()
    }

    #[test]
    fn a_cancellation_names_its_own_day_up_to_five_days_after_the_charge() {
        for named in [10, 12, 15] {
            // Booked on the day it names, or the day after.
            for booked in [named, named + 1] {
                let rows = [row(1, 10, -50, None), row(2, booked, 43, Some(named))];
                assert_eq!(ids(&rows), [(1, 2)], "named {named}, booked {booked}");
            }
        }
    }

    #[test]
    fn a_charge_booked_the_day_after_the_named_day_is_found() {
        let rows = [row(1, 11, -50, None), row(2, 11, 43, Some(10))];
        assert_eq!(ids(&rows), [(1, 2)]);
    }

    #[test]
    fn a_charge_swile_never_cancelled_shifts_no_pair() {
        let rows = [
            row(1, 8, -50, None),
            row(2, 10, -50, None),
            row(3, 11, 50, Some(11)),
            row(4, 12, -50, None),
            row(5, 13, 43, Some(13)),
        ];
        assert_eq!(ids(&rows), [(2, 3), (4, 5)]);
    }

    #[test]
    fn a_charge_arriving_after_the_link_takes_nothing_from_it() {
        let linked = |mut row: Movement| {
            row.entry_id = Some(7);
            row
        };
        let rows = [
            linked(row(1, 8, -50, None)),
            linked(row(2, 10, 43, Some(10))),
            row(3, 10, -50, None),
        ];
        assert_eq!(ids(&rows), [(1, 2)]);
    }

    #[test]
    fn two_charges_cancelled_the_same_day_each_get_one() {
        // The ids follow neither order.
        let rows = [
            row(9, 10, -50, None),
            row(3, 11, -50, None),
            row(5, 12, 43, Some(12)),
            row(7, 12, 50, Some(12)),
        ];
        assert_eq!(ids(&rows), [(3, 5), (9, 7)]);
    }

    #[test]
    fn what_cannot_be_told_apart_or_does_not_fit_stays_unpaired() {
        // Two amounts on one day.
        let two = [
            row(1, 1, -50, None),
            row(2, 1, -30, None),
            row(3, 2, 20, Some(2)),
        ];
        assert!(ids(&two).is_empty());
        // No cancellation, a larger one.
        assert!(ids(&[row(1, 1, -50, None)]).is_empty());
        assert!(ids(&[row(1, 1, -50, None), row(2, 2, 60, Some(2))]).is_empty());
        // Six days before the named day, two days after it, or after the cancellation.
        assert!(ids(&[row(1, 1, -50, None), row(2, 7, 40, Some(7))]).is_empty());
        assert!(ids(&[row(1, 4, -50, None), row(2, 5, 40, Some(2))]).is_empty());
        assert!(ids(&[row(1, 3, -50, None), row(2, 2, 40, Some(2))]).is_empty());
    }
}
