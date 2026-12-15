//! FamilyViewController: the family dashboard (what the other members share) and the
//! per-member breakdown of a goal's manual contributions.

use std::collections::{BTreeSet, HashMap};

use axum::extract::State;
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::Serialize;

use super::sharing::{self, ACCOUNT, GOAL, SharingLevel};
use crate::AppState;
use crate::accounts::dto::InstitutionResponse;
use crate::auth::Auth;
use crate::db::{self, DbFromRow, DbHandle};
use crate::error::{AppError, AppResult};
use crate::http::json::Path;
use crate::ledger::model::{ACCOUNT_COLUMNS, Account, AccountStatus, FamilyMember};
use crate::ledger::{access, accounts, members, valuation};
use crate::routes::Routes;

pub fn register(routes: &mut Routes) {
    routes
        .get("/api/family/dashboard", dashboard)
        .get("/api/family/goals/{goalId}/contributions", contributions);
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FamilyDashboardResponse {
    shared_accounts: Vec<SharedAccountInfo>,
    shared_goals: Vec<SharedGoalInfo>,
    #[serde(with = "crate::accounts::jdecimal")]
    total_shared_net_worth: Decimal,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedAccountInfo {
    id: i64,
    owner_name: String,
    name: String,
    #[serde(rename = "type")]
    account_type: String,
    currency: String,
    color: String,
    logo_url: Option<String>,
    logo_key: Option<String>,
    provider: Option<String>,
    institution: Option<InstitutionResponse>,
    is_manual: bool,
    last_synced_at: Option<DateTime<Utc>>,
    status: AccountStatus,
    closed_at: Option<NaiveDate>,
    /// Whether the viewer can open the account: theirs or co-owned. Sharing one shares its balance
    /// only.
    readable: bool,
    /// The owner's part.
    #[serde(with = "crate::accounts::jdecimal")]
    share_percent: Decimal,
    #[serde(with = "crate::accounts::jdecimal")]
    balance: Decimal,
    /// The balance weighed by the owner's part.
    #[serde(with = "crate::accounts::jdecimal")]
    balance_eur: Decimal,
    /// The whole account, in euros too.
    #[serde(with = "crate::accounts::jdecimal")]
    full_balance: Decimal,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedGoalInfo {
    id: i64,
    owner_name: String,
    name: String,
    #[serde(with = "crate::accounts::jdecimal::option")]
    target_amount: Option<Decimal>,
    #[serde(with = "crate::accounts::jdecimal")]
    current_total: Decimal,
    contributions: Vec<ContributionInfo>,
}

/// ContributionInfo and ContributionBreakdownResponse: the same two fields.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContributionInfo {
    member_name: String,
    #[serde(with = "crate::accounts::jdecimal")]
    amount: Decimal,
}

#[derive(DbFromRow)]
struct GoalRow {
    id: i64,
    member_id: i64,
    name: String,
    target_amount: Option<Decimal>,
}

const GOAL_COLUMNS: &str = "id, member_id, name, target_amount";

/// A two-person household needs one settings lookup. Skip queries for private
/// resources entirely and use the direct owner indexes for those that are shared.
async fn shared_by_one(
    conn: &mut DbHandle<'_>,
    owner: i64,
) -> sqlx::Result<(Vec<Account>, Vec<GoalRow>)> {
    let levels: HashMap<_, _> = db::query_as::<(String, SharingLevel)>(
        "SELECT resource_type, sharing_level FROM sharing_settings WHERE member_id = $1",
    )
    .bind(owner)
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .collect();
    let accounts = match levels.get(ACCOUNT) {
        Some(SharingLevel::All) => accounts::find_visible_by_member(&mut *conn, owner).await?,
        Some(SharingLevel::Manual) => {
            let ids = sharing::shared_ids(&mut *conn, owner, ACCOUNT).await?;
            accounts::find_by_ids_and_member(&mut *conn, &ids, owner).await?
        }
        _ => Vec::new(),
    };
    let goals =
        match levels.get(GOAL) {
            Some(SharingLevel::All) => {
                db::query_as(&format!(
                    "SELECT {GOAL_COLUMNS} FROM goal WHERE member_id = $1 ORDER BY created_at, id"
                ))
                .bind(owner)
                .fetch_all(&mut *conn)
                .await?
            }
            Some(SharingLevel::Manual) => {
                let ids = sharing::shared_ids(&mut *conn, owner, GOAL).await?;
                db::query_as(&format!(
                "SELECT {GOAL_COLUMNS} FROM goal WHERE id = ANY($1) AND member_id = $2 ORDER BY id"
            )).bind(&ids).bind(owner).fetch_all(&mut *conn).await?
            }
            _ => Vec::new(),
        };
    Ok((accounts, goals))
}

/// MANUAL also permits an explicitly shared hidden account. Match both resource and
/// owner so stale ids cannot expose another member's data.
async fn shared_accounts(conn: &mut DbHandle<'_>, owners: &[i64]) -> sqlx::Result<Vec<Account>> {
    db::query_as(&format!(
        "SELECT {ACCOUNT_COLUMNS} FROM account a \
         JOIN sharing_settings s ON s.member_id = a.member_id AND s.resource_type = 'ACCOUNT' \
         WHERE a.member_id = ANY($1) AND a.deleted_at IS NULL AND ( \
           (s.sharing_level = 'ALL' AND a.hidden = false AND a.status <> 'ARCHIVED') OR \
           (s.sharing_level = 'MANUAL' AND EXISTS (SELECT 1 FROM shared_resource r \
            WHERE r.owner_member_id = a.member_id AND r.resource_type = 'ACCOUNT' AND r.resource_id = a.id))) \
         ORDER BY a.created_at, a.id"
    )).bind(owners).fetch_all(conn).await
}

async fn shared_goals(conn: &mut DbHandle<'_>, owners: &[i64]) -> sqlx::Result<Vec<GoalRow>> {
    db::query_as(
        "SELECT g.id, g.member_id, g.name, g.target_amount FROM goal g \
         JOIN sharing_settings s ON s.member_id = g.member_id AND s.resource_type = 'GOAL' \
         WHERE g.member_id = ANY($1) AND (s.sharing_level = 'ALL' OR \
           (s.sharing_level = 'MANUAL' AND EXISTS (SELECT 1 FROM shared_resource r \
            WHERE r.owner_member_id = g.member_id AND r.resource_type = 'GOAL' AND r.resource_id = g.id))) \
         ORDER BY CASE WHEN s.sharing_level = 'ALL' THEN g.created_at END, g.id"
    ).bind(owners).fetch_all(conn).await
}

/// Each goal's live (not soft-deleted) linked accounts, keyed by goal id.
async fn goal_accounts(
    conn: &mut DbHandle<'_>,
    goal_ids: &[i64],
) -> sqlx::Result<HashMap<i64, Vec<Account>>> {
    let links: Vec<(i64, i64)> = db::query_as(
        "SELECT goal_id, account_id FROM goal_account WHERE goal_id = ANY($1) ORDER BY goal_id, account_id",
    )
    .bind(goal_ids)
    .fetch_all(&mut *conn)
    .await?;
    let ids: Vec<i64> = links
        .iter()
        .map(|(_, a)| *a)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let by_id: HashMap<i64, Account> = accounts::find_by_ids(&mut *conn, &ids)
        .await?
        .into_iter()
        .map(|a| (a.id, a))
        .collect();
    let mut out: HashMap<i64, Vec<Account>> = HashMap::new();
    for (goal_id, account_id) in links {
        if let Some(account) = by_id.get(&account_id) {
            out.entry(goal_id).or_default().push(account.clone());
        }
    }
    Ok(out)
}

/// Every member's positive total of manual contributions to the goal, in member order.
async fn contributions_of(
    conn: &mut DbHandle<'_>,
    goal_id: i64,
    all_members: &[FamilyMember],
) -> sqlx::Result<Vec<ContributionInfo>> {
    Ok(contributions_by_goal(conn, &[goal_id], all_members)
        .await?
        .remove(&goal_id)
        .unwrap_or_default())
}

/// [`contributions_of`] for several goals in one query.
async fn contributions_by_goal(
    conn: &mut DbHandle<'_>,
    goal_ids: &[i64],
    all_members: &[FamilyMember],
) -> sqlx::Result<HashMap<i64, Vec<ContributionInfo>>> {
    if goal_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let sum_sql = if conn.is_sqlite() {
        "SELECT goal_id, member_id, dec_sum(amount) AS amount FROM goal_manual_contribution \
         WHERE goal_id = ANY($1) AND member_id IS NOT NULL GROUP BY goal_id, member_id"
    } else {
        "SELECT goal_id, member_id, SUM(amount) FROM goal_manual_contribution \
         WHERE goal_id = ANY($1) AND member_id IS NOT NULL GROUP BY goal_id, member_id"
    };
    let mut totals: HashMap<i64, HashMap<i64, Decimal>> = HashMap::new();
    for (goal_id, member_id, amount) in db::query_as::<(i64, i64, Decimal)>(sum_sql)
        .bind(goal_ids)
        .fetch_all(&mut *conn)
        .await?
    {
        totals.entry(goal_id).or_default().insert(member_id, amount);
    }
    Ok(totals
        .into_iter()
        .map(|(goal_id, by_member)| {
            let list = all_members
                .iter()
                .filter_map(|m| {
                    let total = *by_member.get(&m.id)?;
                    (total > Decimal::ZERO).then(|| ContributionInfo {
                        member_name: m.display_name.clone(),
                        amount: total,
                    })
                })
                .collect();
            (goal_id, list)
        })
        .collect())
}

/// The live EUR value of each account from one batched read, with the liability sign
/// (a LOAN is negative), as [`valuation::signed_live_balance_eur`] gives it one by one.
async fn signed_live_balances(
    conn: &mut DbHandle<'_>,
    prices: &dyn crate::ledger::prices::PriceRead,
    accounts: &[Account],
    today: chrono::NaiveDate,
) -> sqlx::Result<HashMap<i64, Decimal>> {
    let batch = valuation::ValuationBatch::load(conn, accounts).await?;
    valuation::prefetch_batch(prices, accounts, &batch, today).await;
    let mut out = HashMap::with_capacity(accounts.len());
    for account in accounts {
        let live = valuation::valuation_from_batch(prices, account, &batch, today)
            .await
            .live_eur;
        let signed = if account.account_type == crate::ledger::model::AccountType::Loan {
            -live
        } else {
            live
        };
        out.insert(account.id, signed);
    }
    Ok(out)
}

pub async fn dashboard(
    State(state): State<AppState>,
    auth: Auth,
) -> AppResult<axum::Json<FamilyDashboardResponse>> {
    let today = state.clock.today();
    let prices = &*state.ledger.prices;
    let mut conn = state.db.pool_handle();
    let all_members = members::find_all(&mut conn).await?;
    let mut shared_account_infos = Vec::new();
    let mut shared_goal_infos = Vec::new();
    let mut total = Decimal::ZERO;

    let owners: Vec<_> = all_members
        .iter()
        .filter(|m| m.id != auth.member_id)
        .map(|m| m.id)
        .collect();
    let (mut accounts, goals) = match owners.as_slice() {
        [] => (Vec::new(), Vec::new()),
        [owner] => shared_by_one(&mut conn, *owner).await?,
        _ => (
            shared_accounts(&mut conn, &owners).await?,
            shared_goals(&mut conn, &owners).await?,
        ),
    };
    accounts.retain(|a| !a.exclude_from_net_worth && a.status != AccountStatus::Archived);
    let viewer_shares = access::shares_for(&mut conn, &accounts, auth.member_id).await?;

    // Viewer's own visible accounts co-owned with another family member (share_percent > 0):
    // list each partner's slice under that partner so joint assets held under one member still
    // appear on the family dashboard. Strictly personal accounts (no co-owner row) stay private.
    let mut co_owned_entries: Vec<(i64, Account, Decimal)> = Vec::new();
    if !owners.is_empty() {
        let mut own_visible = accounts::find_visible_by_member(&mut conn, auth.member_id).await?;
        own_visible.retain(|a| !a.exclude_from_net_worth);
        if !own_visible.is_empty() {
            let own_ids: Vec<i64> = own_visible.iter().map(|a| a.id).collect();
            let own_by_id: HashMap<i64, Account> =
                own_visible.into_iter().map(|a| (a.id, a)).collect();
            let mut by_account: HashMap<i64, Vec<(i64, Decimal)>> = HashMap::new();
            for row in access::ownerships_of_accounts(&mut conn, &own_ids).await? {
                if row.member_id != auth.member_id && row.share_percent > Decimal::ZERO {
                    by_account
                        .entry(row.account_id)
                        .or_default()
                        .push((row.member_id, row.share_percent));
                }
            }
            for account_id in own_ids {
                let Some(co_owners) = by_account.remove(&account_id) else {
                    continue;
                };
                if let Some(account) = own_by_id.get(&account_id) {
                    for (other_member_id, share_percent) in co_owners {
                        co_owned_entries.push((other_member_id, account.clone(), share_percent));
                    }
                }
            }
        }
    }

    let owner_shares = access::shares_by(&mut conn, &accounts, |a| a.member_id).await?;
    let mut shares_by_pair: HashMap<(i64, i64), Decimal> = HashMap::new();
    for account in &accounts {
        shares_by_pair.insert(
            (account.member_id, account.id),
            owner_shares.get(&account.id).copied().unwrap_or_default(),
        );
    }
    for (other_member_id, account, share_percent) in &co_owned_entries {
        shares_by_pair
            .entry((*other_member_id, account.id))
            .or_insert(*share_percent);
    }

    let mut all_accounts_to_value: Vec<Account> = accounts.clone();
    let mut valued_ids: BTreeSet<i64> = accounts.iter().map(|a| a.id).collect();
    for (_, account, _) in &co_owned_entries {
        if valued_ids.insert(account.id) {
            all_accounts_to_value.push(account.clone());
        }
    }
    let balances = signed_live_balances(&mut conn, prices, &all_accounts_to_value, today).await?;

    let mut by_owner: HashMap<i64, Vec<Account>> = HashMap::new();
    let mut seen_per_owner: HashMap<i64, BTreeSet<i64>> = HashMap::new();
    for account in accounts {
        if seen_per_owner
            .entry(account.member_id)
            .or_default()
            .insert(account.id)
        {
            by_owner.entry(account.member_id).or_default().push(account);
        }
    }
    for (other_member_id, account, _) in co_owned_entries {
        if seen_per_owner
            .entry(other_member_id)
            .or_default()
            .insert(account.id)
        {
            by_owner.entry(other_member_id).or_default().push(account);
        }
    }
    let mut goals_by_owner: HashMap<i64, Vec<GoalRow>> = HashMap::new();
    for goal in goals {
        goals_by_owner.entry(goal.member_id).or_default().push(goal);
    }

    // Keep the original member order and evaluate pocket inclusion per owner.
    for member in all_members.iter().filter(|m| m.id != auth.member_id) {
        let accounts = by_owner.remove(&member.id).unwrap_or_default();
        let listed: BTreeSet<i64> = accounts
            .iter()
            .filter(|a| a.status.is_open())
            .map(|a| a.id)
            .collect();
        for account in &accounts {
            let signed = balances.get(&account.id).copied().unwrap_or_default();
            let share_percent = shares_by_pair
                .get(&(member.id, account.id))
                .copied()
                .unwrap_or_default();
            let balance_eur = access::weigh(signed, share_percent);
            // A pocket is inside its parent wallet's balance; it counts only when the parent
            // is not listed to carry it. A closed account is listed but no longer counts.
            if account.status.is_open()
                && account
                    .parent_account_id
                    .is_none_or(|p| !listed.contains(&p))
            {
                total += balance_eur;
            }
            shared_account_infos.push(SharedAccountInfo {
                id: account.id,
                owner_name: member.display_name.clone(),
                name: account.name.clone(),
                account_type: account.account_type.as_str().to_owned(),
                currency: account.currency.clone(),
                color: account.color.clone(),
                logo_url: account.logo_url.clone(),
                logo_key: account.logo_key.clone(),
                provider: account.provider.clone(),
                // The logo is served to the owner only.
                institution: InstitutionResponse::from_account(account).map(|i| {
                    InstitutionResponse {
                        has_logo: i.has_logo && account.member_id == auth.member_id,
                        ..i
                    }
                }),
                is_manual: account.is_manual,
                last_synced_at: account.last_synced_at,
                status: account.status,
                closed_at: account.closed_at,
                readable: account.member_id == auth.member_id
                    || viewer_shares
                        .get(&account.id)
                        .is_some_and(|share| *share > Decimal::ZERO),
                share_percent: share_percent.normalize(),
                balance: account.current_balance,
                balance_eur,
                full_balance: signed,
            });
        }

        let goals = goals_by_owner.remove(&member.id).unwrap_or_default();
        if goals.is_empty() {
            continue;
        }
        let goal_ids: Vec<i64> = goals.iter().map(|g| g.id).collect();
        let linked = goal_accounts(&mut conn, &goal_ids).await?;
        let mut distinct: Vec<Account> = Vec::new();
        let mut seen = BTreeSet::new();
        for account in linked.values().flatten() {
            if seen.insert(account.id) {
                distinct.push(account.clone());
            }
        }
        let goal_shares = access::shares_for(&mut conn, &distinct, member.id).await?;
        let goal_balances = signed_live_balances(&mut conn, prices, &distinct, today).await?;
        let mut contributions = contributions_by_goal(&mut conn, &goal_ids, &all_members).await?;
        for goal in goals {
            let mut current_total = Decimal::ZERO;
            for account in linked.get(&goal.id).map(Vec::as_slice).unwrap_or_default() {
                let signed = goal_balances.get(&account.id).copied().unwrap_or_default();
                current_total += access::weigh(
                    signed,
                    goal_shares.get(&account.id).copied().unwrap_or_default(),
                );
            }
            let contributions = contributions.remove(&goal.id).unwrap_or_default();
            shared_goal_infos.push(SharedGoalInfo {
                id: goal.id,
                owner_name: member.display_name.clone(),
                name: goal.name,
                target_amount: goal.target_amount,
                current_total,
                contributions,
            });
        }
    }

    Ok(axum::Json(FamilyDashboardResponse {
        shared_accounts: shared_account_infos,
        shared_goals: shared_goal_infos,
        total_shared_net_worth: total,
    }))
}

/// Whether the owner shares this goal with the family.
async fn goal_visible(conn: &mut DbHandle<'_>, goal: &GoalRow) -> sqlx::Result<bool> {
    Ok(
        match sharing::level(&mut *conn, goal.member_id, GOAL).await? {
            SharingLevel::None => false,
            SharingLevel::All => true,
            SharingLevel::Manual => {
                sharing::is_shared(&mut *conn, goal.member_id, GOAL, goal.id).await?
            }
        },
    )
}

async fn contributions(
    State(state): State<AppState>,
    auth: Auth,
    Path(goal_id): Path<i64>,
) -> AppResult<axum::Json<Vec<ContributionInfo>>> {
    let mut conn = state.db.pool_handle();
    let all_members = members::find_all(&mut conn).await?;
    let goal: GoalRow = db::query_as(&format!("SELECT {GOAL_COLUMNS} FROM goal WHERE id = $1"))
        .bind(goal_id)
        .fetch_optional(&mut conn)
        .await?
        .ok_or_else(|| AppError::NotFound("Goal not found".into()))?;
    if goal.member_id != auth.member_id && !goal_visible(&mut conn, &goal).await? {
        return Err(AppError::Forbidden("Goal not accessible".into()));
    }
    Ok(axum::Json(
        contributions_of(&mut conn, goal_id, &all_members).await?,
    ))
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, NaiveDate};

    use super::*;
    use crate::db::Db;
    use crate::db::sqlite::{SqliteDb, migrate};

    #[tokio::test]
    async fn contributions_of_uses_exact_dec_sum_on_sqlite() {
        let sq = SqliteDb::open_in_memory().unwrap();
        sq.with_conn(|c| Ok(migrate::migrate(c).unwrap())).unwrap();
        let db = Db::from(sq);

        let alice_id: i64 =
            db::query_scalar("INSERT INTO family_member (display_name) VALUES ($1) RETURNING id")
                .bind("Alice")
                .fetch_one(&db)
                .await
                .unwrap();
        let bob_id: i64 =
            db::query_scalar("INSERT INTO family_member (display_name) VALUES ($1) RETURNING id")
                .bind("Bob")
                .fetch_one(&db)
                .await
                .unwrap();
        let goal_id: i64 = db::query_scalar(
            "INSERT INTO goal (name, target_amount, deadline, member_id, type) \
             VALUES ($1, $2, $3, $4, 'SAVINGS_TARGET') RETURNING id",
        )
        .bind("House")
        .bind(Decimal::new(10000, 0))
        .bind(NaiveDate::from_ymd_opt(2030, 1, 1).unwrap())
        .bind(alice_id)
        .fetch_one(&db)
        .await
        .unwrap();

        for (ym, member_id, amount) in [
            ("2025-01", alice_id, "0.10"),
            ("2025-02", alice_id, "0.20"),
            ("2025-03", bob_id, "125.45"),
        ] {
            db::query(
                "INSERT INTO goal_manual_contribution (goal_id, year_month, amount, member_id) \
                 VALUES ($1, $2, $3, $4)",
            )
            .bind(goal_id)
            .bind(ym)
            .bind(amount.parse::<Decimal>().unwrap())
            .bind(member_id)
            .execute(&db)
            .await
            .unwrap();
        }

        let epoch = DateTime::from_timestamp(0, 0).unwrap();
        let members = vec![
            FamilyMember {
                id: alice_id,
                display_name: "Alice".to_owned(),
                avatar_color: "#6366f1".to_owned(),
                managed: false,
                created_at: epoch,
            },
            FamilyMember {
                id: bob_id,
                display_name: "Bob".to_owned(),
                avatar_color: "#10b981".to_owned(),
                managed: false,
                created_at: epoch,
            },
        ];

        let mut conn = db.pool_handle();
        let result = contributions_of(&mut conn, goal_id, &members)
            .await
            .unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].member_name, "Alice");
        assert_eq!(result[0].amount.to_string(), "0.30");
        assert_eq!(result[1].member_name, "Bob");
        assert_eq!(result[1].amount.to_string(), "125.45");
    }
}
