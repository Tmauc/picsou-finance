//! One payment behind several expenses. Everything linked to one another, directly or not, is a
//! group: its transactions carry one share, computed over all of its expenses.

use std::collections::{BTreeSet, HashMap, HashSet};

use chrono::NaiveDate;
use rust_decimal::Decimal;

use super::{
    Leg, Role, cash, links_of_member, load_legs, set_link_share, share_of_legs, swile, to_eur,
};
use crate::db::{self, DbExec, DbFromRow, DbTx};
use crate::ledger::prices::PriceRead;

/// Entries and transactions reached from one another through links, both sorted.
#[derive(Debug, PartialEq, Eq)]
pub struct Group {
    pub entry_ids: Vec<i64>,
    pub tx_ids: Vec<i64>,
}

pub fn groups(links: &HashMap<i64, Vec<i64>>) -> Vec<Group> {
    let mut holders: HashMap<i64, Vec<i64>> = HashMap::new();
    for (entry, txs) in links {
        for tx in txs {
            holders.entry(*tx).or_default().push(*entry);
        }
    }
    let mut starts: Vec<i64> = links.keys().copied().collect();
    starts.sort_unstable();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for start in starts {
        if links[&start].is_empty() || !seen.insert(start) {
            continue;
        }
        let mut entries = BTreeSet::new();
        let mut txs = BTreeSet::new();
        let mut stack = vec![start];
        while let Some(entry) = stack.pop() {
            entries.insert(entry);
            for tx in links[&entry].iter().filter(|tx| txs.insert(**tx)) {
                stack.extend(holders[tx].iter().copied().filter(|e| seen.insert(*e)));
            }
        }
        out.push(Group {
            entry_ids: entries.into_iter().collect(),
            tx_ids: txs.into_iter().collect(),
        });
    }
    out
}

/// What an entry brings to its group.
#[derive(Debug, Clone, DbFromRow)]
pub struct Terms {
    pub id: i64,
    pub entry_date: NaiveDate,
    pub entry_type: String,
    pub description: String,
    pub total_amount: Decimal,
    pub currency: String,
    pub other_share: Decimal,
    pub match_status: String,
}

impl Terms {
    /// Only an expense the member paid shares its payment with another.
    pub fn may_share(&self) -> bool {
        self.entry_type == "NORMAL"
            && Role::of_status(&self.match_status) != Role::CoPayer
            && Role::of_status(&self.match_status) != Role::Settlement
    }
}

pub async fn terms_of_member(
    db: impl DbExec<'_>,
    member_id: i64,
) -> sqlx::Result<HashMap<i64, Terms>> {
    let rows: Vec<Terms> = db::query_as(
        "SELECT e.id, e.entry_date, e.entry_type, e.description, e.total_amount, e.currency, \
         e.other_share, e.match_status FROM tricount_entry e \
         JOIN tricount_connection c ON c.id = e.connection_id WHERE c.member_id = $1",
    )
    .bind(member_id)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|t| (t.id, t)).collect())
}

/// The transactions another member's Tricounts explain: never linked twice across members.
pub async fn linked_by_others(db: impl DbExec<'_>, member_id: i64) -> sqlx::Result<HashSet<i64>> {
    let ids: Vec<i64> = db::query_scalar(
        "SELECT l.transaction_id FROM tricount_entry_transaction l \
         JOIN tricount_entry e ON e.id = l.entry_id \
         JOIN tricount_connection c ON c.id = e.connection_id WHERE c.member_id <> $1",
    )
    .bind(member_id)
    .fetch_all(db)
    .await?;
    Ok(ids.into_iter().collect())
}

/// Whether one of these transactions is cash: a withdrawal or a wallet line pays one expense only.
pub async fn holds_cash(
    db: impl DbExec<'_>,
    wallet: Option<i64>,
    tx_ids: &[i64],
) -> sqlx::Result<bool> {
    let rows: Vec<(i64, String)> =
        db::query_as("SELECT account_id, description FROM \"transaction\" WHERE id = ANY($1)")
            .bind(tx_ids)
            .fetch_all(db)
            .await?;
    Ok(rows
        .iter()
        .any(|(account, label)| Some(*account) == wallet || cash::is_withdrawal(label)))
}

/// The transactions of a group and the member's part of each.
pub(super) async fn share_of_group(
    db: impl DbExec<'_>,
    prices: &dyn PriceRead,
    today: NaiveDate,
    terms: &HashMap<i64, Terms>,
    group: &Group,
) -> sqlx::Result<(Vec<Leg>, Decimal)> {
    let legs = load_legs(db, &group.tx_ids).await?;
    let mut other = Decimal::ZERO;
    for entry in group.entry_ids.iter().filter_map(|id| terms.get(id)) {
        other += to_eur(prices, today, entry.other_share, &entry.currency).await;
    }
    let share = share_of_legs(prices, today, &legs, other).await;
    Ok((legs, share))
}

/// Weighs again the groups `select` keeps, after their links changed, and gives their Swile charges
/// the category of the purchase. `prior` is the share a link by hand had computed for each
/// transaction: a share flagged as typed at that value is not the member's.
pub async fn reweigh(
    tx: &mut DbTx<'_>,
    prices: &dyn PriceRead,
    today: NaiveDate,
    member_id: i64,
    prior: &HashMap<i64, Decimal>,
    select: impl Fn(&Group) -> bool,
) -> sqlx::Result<()> {
    let terms = terms_of_member(&mut *tx, member_id).await?;
    let links = links_of_member(&mut *tx, member_id).await?;
    for group in groups(&links).iter().filter(|g| select(g)) {
        // What a co-payer or a reimbursement holds is the sync's.
        let self_paid = group.entry_ids.iter().all(|id| {
            terms
                .get(id)
                .is_some_and(|t| Role::of_status(&t.match_status) == Role::SelfPaid)
        });
        if !self_paid {
            continue;
        }
        let (legs, share) = share_of_group(&mut *tx, prices, today, &terms, group).await?;
        for leg in legs
            .iter()
            .filter(|l| !l.is_typed(prior.get(&l.id).copied()))
        {
            set_link_share(&mut *tx, leg.id, share).await?;
        }
        swile::give_category_back(tx, &group.tx_ids).await?;
        swile::take_purchase_category(tx, &group.tx_ids).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_holds_everything_reached_from_one_another() {
        let links = HashMap::from([
            (1, vec![10, 11]),
            (2, vec![11]),
            (3, vec![12]),
            (4, vec![12, 13]),
            (5, vec![14]),
            (6, vec![]),
        ]);
        let group = |entry_ids: &[i64], tx_ids: &[i64]| Group {
            entry_ids: entry_ids.to_vec(),
            tx_ids: tx_ids.to_vec(),
        };
        assert_eq!(
            groups(&links),
            [
                group(&[1, 2], &[10, 11]),
                group(&[3, 4], &[12, 13]),
                group(&[5], &[14]),
            ]
        );
    }
}
