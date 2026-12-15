//! Each member has their own categories, and a transaction carries the one of the member who owns
//! its account. Read by a co-owner, it must fall in the co-owner's own category: the same slug,
//! else the same name, else the parent's. A category never crosses its kind, so a transfer stays
//! a transfer. One that matches nothing keeps its owner's name.

use std::collections::{BTreeSet, HashMap};

use chrono::{DateTime, Utc};

use super::categorize;
use super::model::Category;
use super::sync_values::java_is_blank;
use crate::db::Db;

/// The categories of other members, mapped to the reader's. Empty for a member who shares nothing.
#[derive(Debug, Default)]
pub struct CategoryBridge {
    own_by_foreign: HashMap<i64, i64>,
}

impl CategoryBridge {
    /// `owners` are the members whose rows are about to be read, the reader included or not.
    pub async fn load(
        db: &Db,
        reader_id: i64,
        owners: impl IntoIterator<Item = i64>,
        now: DateTime<Utc>,
    ) -> sqlx::Result<Self> {
        let others: BTreeSet<i64> = owners.into_iter().filter(|id| *id != reader_id).collect();
        if others.is_empty() {
            return Ok(Self::default());
        }
        categorize::ensure_seeded(db, reader_id, now).await?;
        let own = categorize::categories_of_member(db, reader_id, true).await?;
        let mut own_by_foreign = HashMap::new();
        for owner_id in others {
            let foreign = categorize::categories_of_member(db, owner_id, true).await?;
            own_by_foreign.extend(map(&own, &foreign));
        }
        Ok(Self { own_by_foreign })
    }

    /// The reader's category for this one: itself when it is theirs, or matches none of theirs.
    pub fn own(&self, category_id: i64) -> i64 {
        self.own_by_foreign
            .get(&category_id)
            .copied()
            .unwrap_or(category_id)
    }

    /// These categories of the reader, and every category of the others that stands for one.
    pub fn with_foreign(&self, own_ids: &[i64]) -> Vec<i64> {
        let mut ids = own_ids.to_vec();
        ids.extend(
            self.own_by_foreign
                .iter()
                .filter(|(_, own)| own_ids.contains(own))
                .map(|(foreign, _)| *foreign),
        );
        ids
    }
}

fn map(own: &[Category], foreign: &[Category]) -> Vec<(i64, i64)> {
    let twin = |wanted: &Category| {
        let slug = wanted.slug.as_deref().filter(|s| !java_is_blank(s));
        let name = wanted.name.trim().to_lowercase();
        let same_kind = || own.iter().filter(|c| c.kind == wanted.kind);
        same_kind()
            .find(|c| slug.is_some() && c.slug.as_deref() == slug)
            .or_else(|| same_kind().find(|c| c.name.trim().to_lowercase() == name))
    };
    foreign
        .iter()
        .filter_map(|category| {
            let parent = || foreign.iter().find(|p| Some(p.id) == category.parent_id);
            let found = twin(category).or_else(|| parent().and_then(twin))?;
            Some((category.id, found.id))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::model::CategoryKind;

    fn category(
        id: i64,
        slug: Option<&str>,
        name: &str,
        kind: CategoryKind,
        parent_id: Option<i64>,
    ) -> Category {
        Category {
            id,
            member_id: 0,
            parent_id,
            name: name.to_owned(),
            slug: slug.map(str::to_owned),
            kind,
            color: String::new(),
            icon: None,
            is_default: false,
            archived: false,
            sort_order: 0,
        }
    }

    #[test]
    fn slug_then_name_then_parent_and_never_another_kind() {
        use CategoryKind::{Expense, Income, Transfer};
        let own = [
            category(51, Some("courses"), "Groceries", Expense, None),
            category(52, None, "École", Expense, None),
            category(53, Some("epargne"), "Épargne", Income, None),
        ];
        let foreign = [
            category(1, Some("courses"), "Courses", Expense, None),
            category(2, None, " école ", Expense, None),
            category(3, None, "Primeur", Expense, Some(1)),
            category(4, Some("epargne"), "Épargne", Transfer, None),
            category(5, None, "Alice only", Expense, None),
        ];
        assert_eq!(map(&own, &foreign), vec![(1, 51), (2, 52), (3, 51)]);
    }
}
