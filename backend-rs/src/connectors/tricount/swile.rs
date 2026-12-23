//! The Swile complement on a bank card. Swile takes 50.00 from the linked card, then cancels what
//! it did not need: what the pair really cost is the charge less the cancellation. The pairs are read
//! from the bank rows, which are never rewritten.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{Days, NaiveDate};
use rust_decimal::Decimal;

use crate::db::{self, DbExec, DbFromRow};

use super::matching::normalize_text;

const CHARGE_LABEL: &str = "transaction carte swile";
const CANCEL_PREFIX: &str = "annulation de la transaction carte du ";
/// The latest a cancellation comes back.
const CANCEL_DAYS: u64 = 10;
/// How long after the date it names a charge can be booked.
const BOOKING_DAYS: u64 = 3;

#[derive(Debug, Clone, DbFromRow)]
pub struct Movement {
    pub id: i64,
    pub account_id: i64,
    pub date: NaiveDate,
    pub description: String,
    pub amount: Decimal,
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

/// The date of the charge a cancellation names.
fn cancelled_date(label: &str) -> Option<NaiveDate> {
    let rest = label.strip_prefix(CANCEL_PREFIX)?.strip_suffix(" swile")?;
    let mut parts = rest.split(' ').map(|p| p.parse::<u32>().ok());
    let (day, month, year) = (parts.next()??, parts.next()??, parts.next()??);
    NaiveDate::from_ymd_opt(i32::try_from(year).ok()?, month, day)
}

/// One cancellation for one charge of the same account, at most as large as it. The cancellation
/// names the day of its charge, which tells it from a new charge booked on the day it comes back.
/// Charges of that day with different amounts cannot be told apart: they stay unpaired.
pub fn pair(rows: &[Movement]) -> Vec<Complement> {
    let mut charges: Vec<&Movement> = Vec::new();
    let mut refunds: Vec<(NaiveDate, &Movement)> = Vec::new();
    for row in rows {
        let label = normalize_text(&row.description);
        if row.amount.is_sign_negative() && label == CHARGE_LABEL {
            charges.push(row);
        } else if row.amount > Decimal::ZERO
            && let Some(named) = cancelled_date(&label)
        {
            refunds.push((named, row));
        }
    }
    refunds.sort_by_key(|(named, r)| (*named, r.date, r.id));
    charges.sort_by_key(|c| (c.date, c.id));

    let mut used: HashSet<i64> = HashSet::new();
    let mut pairs = Vec::new();
    for (named, refund) in refunds {
        let earliest = refund.date.checked_sub_days(Days::new(CANCEL_DAYS));
        let latest = named.checked_add_days(Days::new(BOOKING_DAYS));
        let open: Vec<&&Movement> = charges
            .iter()
            .filter(|c| c.account_id == refund.account_id && !used.contains(&c.id))
            .filter(|c| -c.amount >= refund.amount && c.date <= refund.date)
            .filter(|c| earliest.is_none_or(|e| c.date >= e))
            .filter(|c| {
                c.date == named
                    || (c.date > named
                        && c.date < refund.date
                        && latest.is_some_and(|l| c.date <= l))
            })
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
        "SELECT id, account_id, date, description, amount FROM \"transaction\" \
         WHERE account_id = ANY($1) AND is_manual = false AND LOWER(description) LIKE '%swile%'",
    )
    .bind(account_ids)
    .fetch_all(db)
    .await?;
    Ok(pair(&rows))
}

#[derive(DbFromRow)]
struct LinkedMovement {
    entry_id: i64,
    id: i64,
    account_id: i64,
    date: NaiveDate,
    description: String,
    amount: Decimal,
}

/// What a linked pair counts for in the budget, by transaction: the net on the charge, nothing on
/// the cancellation. A pair linked to no Tricount entry counts as the bank shows it.
pub async fn budget_amounts(
    db: impl DbExec<'_>,
    account_ids: &[i64],
) -> sqlx::Result<HashMap<i64, Decimal>> {
    let linked: Vec<LinkedMovement> = db::query_as(
        "SELECT l.entry_id, t.id, t.account_id, t.date, t.description, t.amount \
         FROM tricount_entry_transaction l JOIN \"transaction\" t ON t.id = l.transaction_id \
         WHERE t.account_id = ANY($1) AND LOWER(t.description) LIKE '%swile%'",
    )
    .bind(account_ids)
    .fetch_all(db)
    .await?;
    let mut entries: BTreeMap<i64, Vec<Movement>> = BTreeMap::new();
    for row in linked {
        entries.entry(row.entry_id).or_default().push(Movement {
            id: row.id,
            account_id: row.account_id,
            date: row.date,
            description: row.description,
            amount: row.amount,
        });
    }
    Ok(entries
        .values()
        .flat_map(|rows| pair(rows))
        .flat_map(|p| [(p.charge_id, -p.net()), (p.refund_id, Decimal::ZERO)])
        .collect())
}

#[derive(DbFromRow)]
struct CategorizedLeg {
    id: i64,
    account_id: i64,
    date: NaiveDate,
    description: String,
    amount: Decimal,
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
        "SELECT t.id, t.account_id, t.date, t.description, t.amount, t.category_id, \
         t.category_manual, CAST(c.kind AS TEXT) AS category_kind FROM \"transaction\" t \
         LEFT JOIN category c ON c.id = t.category_id WHERE t.id = ANY($1) ORDER BY t.id",
    )
    .bind(tx_ids)
    .fetch_all(&mut *tx)
    .await?;
    let movements: Vec<Movement> = legs
        .iter()
        .map(|l| Movement {
            id: l.id,
            account_id: l.account_id,
            date: l.date,
            description: l.description.clone(),
            amount: l.amount,
        })
        .collect();
    let pairs = pair(&movements);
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
         FROM tricount_entry_transaction l WHERE l.transaction_id = \"transaction\".id) \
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

    fn row(id: i64, day: u32, amount: i64, cancelled: Option<u32>) -> Movement {
        Movement {
            id,
            account_id: 1,
            date: NaiveDate::from_ymd_opt(2025, 3, day).unwrap(),
            description: cancelled.map_or("Transaction carte : Swile".to_owned(), |d| {
                format!("Annulation de la transaction carte du {d:02}/03/2025 : Swile")
            }),
            amount: Decimal::from(amount),
        }
    }

    fn ids(rows: &[Movement]) -> Vec<(i64, i64)> {
        pair(rows)
            .iter()
            .map(|p| (p.charge_id, p.refund_id))
            .collect()
    }

    #[test]
    fn a_cancellation_goes_to_the_charge_it_names_not_to_the_one_of_its_day() {
        let rows = [
            row(9, 2, -50, None),
            row(3, 2, 43, Some(1)),
            row(7, 1, -50, None),
            row(1, 4, 50, Some(2)),
        ];
        assert_eq!(ids(&rows), [(7, 3), (9, 1)]);
    }

    #[test]
    fn what_cannot_be_told_apart_or_does_not_fit_stays_unpaired() {
        // Two amounts on the named day.
        let two = [
            row(1, 1, -50, None),
            row(2, 1, -30, None),
            row(3, 2, 20, Some(1)),
        ];
        assert!(ids(&two).is_empty());
        // No cancellation, a larger one, a late one, one naming another day.
        assert!(ids(&[row(1, 1, -50, None)]).is_empty());
        assert!(ids(&[row(1, 1, -50, None), row(2, 2, 60, Some(1))]).is_empty());
        assert!(ids(&[row(1, 1, -50, None), row(2, 12, 40, Some(1))]).is_empty());
        assert!(ids(&[row(1, 5, -50, None), row(2, 6, 40, Some(1))]).is_empty());
    }

    #[test]
    fn a_charge_booked_after_its_date_is_found() {
        assert_eq!(
            ids(&[row(1, 3, -50, None), row(2, 5, 43, Some(1))]),
            [(1, 2)]
        );
    }
}
