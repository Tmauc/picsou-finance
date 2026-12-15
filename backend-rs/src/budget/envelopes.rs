//! BudgetController and BudgetService: one monthly cap per category, scored against the active
//! payday cycle. Spent is derived on read (outflows are negative, so spent = -sum), and a parent
//! envelope covers its whole subtree. Each scope has its own envelopes; the joint ones belong to
//! everybody who runs the shared bank accounts. An envelope can carry what the cycle before left
//! unspent.

use std::collections::{HashMap, HashSet};

use axum::extract::State;
use axum::http::StatusCode;
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::categories::{self, category_not_found};
use super::cycle::{self, CycleRange};
use super::lens::{Lens, Scope};
use super::params::Params;
use super::{jdec, repo, settings};
use crate::AppState;
use crate::auth::Auth;
use crate::db::DbFromRow;
use crate::error::{AppError, AppResult};
use crate::http::json::{Errors, Json, Path, Validate};
use crate::ledger::access;
use crate::ledger::category_bridge::CategoryBridge;
use crate::ledger::decimal::{HALF_UP, divide};
use crate::ledger::model::{Category, CategoryKind};
use crate::routes::Routes;

pub fn register(routes: &mut Routes) {
    routes
        .get("/api/budgets", find_all)
        .post("/api/budgets", create)
        .put("/api/budgets/{id}", update)
        .delete("/api/budgets/{id}", delete);
}

/// How an envelope is followed: a charge that is paid or not, or a spending that goes on all cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum EnvelopeKind {
    Fixed,
    #[default]
    Flex,
}

impl EnvelopeKind {
    /// The name in the `budget.kind` column.
    fn as_str(self) -> &'static str {
        match self {
            Self::Fixed => "FIXED",
            Self::Flex => "FLEX",
        }
    }
}

const COLUMNS: &str = "id, category_id, monthly_limit, scope, kind, rollover_enabled, created_at";

#[derive(Debug, Clone, DbFromRow)]
struct BudgetRow {
    id: i64,
    category_id: i64,
    monthly_limit: Decimal,
    scope: String,
    kind: String,
    rollover_enabled: bool,
    created_at: DateTime<Utc>,
}

impl BudgetRow {
    fn scope(&self) -> Scope {
        self.scope.parse().unwrap_or_default()
    }

    fn kind(&self) -> EnvelopeKind {
        if self.kind == EnvelopeKind::Fixed.as_str() {
            EnvelopeKind::Fixed
        } else {
            EnvelopeKind::Flex
        }
    }

    /// Whether the envelope carries what `previous` left: one made since then had no limit to leave
    /// anything of.
    fn carries(&self, previous: CycleRange) -> bool {
        self.rollover_enabled && self.created_at.date_naive() <= previous.end
    }
}

/// The signed sums of an envelope's rows, over the cycle under way and, when it carries its
/// leftover, over the one before.
#[derive(Clone, Copy)]
struct Signed {
    current: Decimal,
    previous: Option<Decimal>,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetResponse {
    pub id: i64,
    pub category_id: i64,
    pub category_name: String,
    pub category_kind: CategoryKind,
    pub category_color: String,
    pub category_icon: Option<String>,
    #[serde(with = "jdec")]
    pub monthly_limit: Decimal,
    #[serde(with = "jdec")]
    pub spent: Decimal,
    #[serde(with = "jdec")]
    pub remaining: Decimal,
    #[serde(with = "jdec")]
    pub percent: Decimal,
    pub over_budget: bool,
    pub rollup: bool,
    pub scope: Scope,
    pub kind: EnvelopeKind,
    pub rollover_enabled: bool,
    /// What the cycle before left unspent, never negative; zero without the rollover.
    #[serde(with = "jdec")]
    pub rollover_amount: Decimal,
    /// The limit and the rollover together, which `remaining`, `percent` and `over_budget` read.
    #[serde(with = "jdec")]
    pub effective_limit: Decimal,
    /// The part of the cycle gone by, today included.
    #[serde(with = "jdec")]
    pub cycle_progress_percent: Decimal,
    pub cycle_start: NaiveDate,
    pub cycle_end: NaiveDate,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetRequest {
    category_id: Option<i64>,
    monthly_limit: Option<Decimal>,
    /// The scope a new envelope belongs to, the member's own by default. An edit keeps its own.
    #[serde(default)]
    scope: Scope,
    /// Absent, a new envelope is FLEX without rollover and an edited one keeps what it has.
    kind: Option<EnvelopeKind>,
    rollover_enabled: Option<bool>,
}

impl Validate for BudgetRequest {
    fn validate(&self, errors: &mut Errors) {
        errors
            .not_null("categoryId", self.category_id.as_ref())
            .not_null("monthlyLimit", self.monthly_limit.as_ref())
            .positive_or_zero("monthlyLimit", self.monthly_limit.as_ref());
    }
}

async fn current_cycle(state: &AppState, member_id: i64) -> AppResult<CycleRange> {
    let day = settings::cycle_start_day(&state.db, member_id).await?;
    Ok(cycle::cycle_for(state.clock.today(), day))
}

fn previous_cycle(cycle: CycleRange) -> CycleRange {
    let end = cycle.start.pred_opt().unwrap_or(cycle.start);
    cycle::cycle_for(end, chrono::Datelike::day(&cycle.start))
}

fn cycle_progress(cycle: CycleRange, today: NaiveDate) -> Decimal {
    let days = |to: NaiveDate| Decimal::from((to - cycle.start).num_days() + 1);
    divide(
        days(today) * Decimal::ONE_HUNDRED,
        days(cycle.end),
        2,
        HALF_UP,
    )
}

fn build_response(
    row: &BudgetRow,
    category: &Category,
    rollup: bool,
    signed: Signed,
    cycle: CycleRange,
    today: NaiveDate,
) -> BudgetResponse {
    let limit = row.monthly_limit;
    let spent = jdec::negate(signed.current);
    let rollover = signed.previous.map(|previous| {
        // Refunds above the spending are income, not a larger leftover.
        let spent = jdec::negate(previous).max(Decimal::ZERO);
        (limit - spent).max(Decimal::ZERO)
    });
    let effective = rollover.map_or(limit, |rollover| limit + rollover);
    let percent = if effective > Decimal::ZERO {
        jdec::multiply(divide(spent, effective, 4, HALF_UP), Decimal::ONE_HUNDRED)
    } else {
        Decimal::ZERO
    };
    BudgetResponse {
        id: row.id,
        category_id: category.id,
        category_name: category.name.clone(),
        category_kind: category.kind,
        category_color: category.color.clone(),
        category_icon: category.icon.clone(),
        monthly_limit: limit,
        spent,
        remaining: effective - spent,
        percent,
        over_budget: spent > effective,
        rollup,
        scope: row.scope(),
        kind: row.kind(),
        rollover_enabled: row.rollover_enabled,
        rollover_amount: rollover.unwrap_or_default(),
        effective_limit: effective,
        cycle_progress_percent: cycle_progress(cycle, today),
        cycle_start: cycle.start,
        cycle_end: cycle.end,
    }
}

async fn response(
    state: &AppState,
    row: &BudgetRow,
    category: &Category,
    member_id: i64,
) -> AppResult<BudgetResponse> {
    let cycle = current_cycle(state, member_id).await?;
    let children = repo::children(&state.db, category.member_id, category.id).await?;
    let rollup = !children.is_empty();
    let mut ids = vec![category.id];
    ids.extend(children.iter().map(|c| c.id));
    let lens = Lens {
        scope: row.scope(),
        ..Lens::default()
    };
    let signed = async |range: CycleRange| {
        let sums =
            repo::sums_by_categories_between(state, member_id, lens, &ids, range.start, range.end)
                .await?;
        AppResult::Ok(sums.values().copied().sum::<Decimal>())
    };
    let previous = previous_cycle(cycle);
    let signed = Signed {
        current: signed(cycle).await?,
        previous: if row.carries(previous) {
            Some(signed(previous).await?)
        } else {
            None
        },
    };
    Ok(build_response(
        row,
        category,
        rollup,
        signed,
        cycle,
        state.clock.today(),
    ))
}

/// The envelopes of a scope the member sees, each on a category of theirs. The joint ones are
/// those of every member they share a bank account with, one per category: the oldest wins, so
/// two partners who each made one before sharing read the same.
async fn visible(state: &AppState, member_id: i64, scope: Scope) -> AppResult<Vec<BudgetRow>> {
    let mut owners = vec![member_id];
    if scope == Scope::Joint {
        owners.extend(access::co_holders(&mut state.db.pool_handle(), member_id, true).await?);
    }
    let mut rows = crate::db::query_as::<BudgetRow>(&format!(
        "SELECT {COLUMNS} FROM budget WHERE member_id = ANY($1) AND scope = $2 ORDER BY id"
    ))
    .bind(&owners)
    .bind(scope.as_str())
    .fetch_all(&state.db)
    .await?;
    let bridge = CategoryBridge::load(&state.db, member_id, owners, state.clock.now()).await?;
    let mut seen = HashSet::new();
    rows.retain_mut(|row| {
        row.category_id = bridge.own(row.category_id);
        seen.insert(row.category_id)
    });
    Ok(rows)
}

pub async fn find_all(
    State(state): State<AppState>,
    auth: Auth,
    params: Params,
) -> AppResult<axum::Json<Vec<BudgetResponse>>> {
    let cycle = current_cycle(&state, auth.member_id).await?;
    let lens = params.lens()?;
    let rows = visible(&state, auth.member_id, lens.scope).await?;
    if rows.is_empty() {
        return Ok(axum::Json(Vec::new()));
    }
    let category_ids: Vec<i64> = rows.iter().map(|r| r.category_id).collect();
    let categories = repo::categories_by_ids(&state.db, &category_ids).await?;
    let child_rows: Vec<(i64, i64)> =
        crate::db::query_as("SELECT parent_id, id FROM category WHERE parent_id = ANY($1)")
            .bind(&category_ids)
            .fetch_all(&state.db)
            .await?;
    let mut children_by_parent: HashMap<i64, Vec<i64>> = HashMap::new();
    for (parent_id, child_id) in child_rows {
        children_by_parent
            .entry(parent_id)
            .or_default()
            .push(child_id);
    }
    let mut all_ids = category_ids;
    for children in children_by_parent.values() {
        all_ids.extend(children.iter().copied());
    }
    let sums = async |range: CycleRange| {
        repo::sums_by_categories_between(
            &state,
            auth.member_id,
            lens,
            &all_ids,
            range.start,
            range.end,
        )
        .await
    };
    let current = sums(cycle).await?;
    let previous_cycle = previous_cycle(cycle);
    let previous = if rows.iter().any(|row| row.carries(previous_cycle)) {
        sums(previous_cycle).await?
    } else {
        HashMap::new()
    };
    let mut out = Vec::with_capacity(rows.len());
    for mut row in rows {
        let category = categories
            .get(&row.category_id)
            .ok_or_else(category_not_found)?;
        let children = children_by_parent
            .get(&row.category_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let rollup = !children.is_empty();
        let signed = |sums: &HashMap<i64, Decimal>| {
            std::iter::once(&row.category_id)
                .chain(children)
                .filter_map(|id| sums.get(id))
                .fold(Decimal::ZERO, |total, amount| total + *amount)
        };
        let signed = Signed {
            current: signed(&current),
            previous: row.carries(previous_cycle).then(|| signed(&previous)),
        };
        row.monthly_limit = repo::column_scale(row.monthly_limit, 2);
        out.push(build_response(
            &row,
            category,
            rollup,
            signed,
            cycle,
            state.clock.today(),
        ));
    }
    Ok(axum::Json(out))
}

/// The envelope that scores a category this cycle: its own, or its parent's, since a parent
/// envelope covers its whole subtree. Only the member's own envelopes count. None when neither
/// has one.
pub async fn covering(
    state: &AppState,
    member_id: i64,
    category_id: i64,
) -> AppResult<Option<BudgetResponse>> {
    let Some(category) =
        crate::ledger::categorize::category_of_member(&state.db, category_id, member_id).await?
    else {
        return Ok(None);
    };
    let ids: Vec<i64> = std::iter::once(category.id)
        .chain(category.parent_id)
        .collect();
    let Some(mut row) = crate::db::query_as::<BudgetRow>(&format!(
        "SELECT {COLUMNS} FROM budget \
         WHERE member_id = $1 AND category_id = ANY($2) AND scope = 'me' \
         ORDER BY CASE WHEN category_id = $3 THEN 0 ELSE 1 END LIMIT 1"
    ))
    .bind(member_id)
    .bind(&ids)
    .bind(category.id)
    .fetch_optional(&state.db)
    .await?
    else {
        return Ok(None);
    };
    let owner = if row.category_id == category.id {
        category
    } else {
        categories::require(&state.db, row.category_id, member_id).await?
    };
    row.monthly_limit = repo::column_scale(row.monthly_limit, 2);
    Ok(Some(response(state, &row, &owner, member_id).await?))
}

/// One budget per category and scope, and never both a parent and one of its children (the child's spend
/// would count twice across the two cards).
async fn assert_assignable(
    state: &AppState,
    category: &Category,
    member_id: i64,
    scope: Scope,
) -> AppResult<()> {
    let taken: HashSet<i64> = visible(state, member_id, scope)
        .await?
        .iter()
        .map(|row| row.category_id)
        .collect();
    if taken.contains(&category.id) {
        return Err(AppError::BadRequest(
            "A budget already exists for this category".into(),
        ));
    }
    if let Some(parent_id) = category.parent_id
        && taken.contains(&parent_id)
    {
        return Err(AppError::BadRequest(
            "This category's parent already has a budget".into(),
        ));
    }
    for child in repo::children(&state.db, member_id, category.id).await? {
        if taken.contains(&child.id) {
            return Err(AppError::BadRequest(
                "A sub-category of this category already has a budget".into(),
            ));
        }
    }
    Ok(())
}

pub async fn create(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<BudgetRequest>,
) -> AppResult<(StatusCode, axum::Json<BudgetResponse>)> {
    let member_id = auth.member_id;
    let category =
        categories::require(&state.db, req.category_id.unwrap_or_default(), member_id).await?;
    assert_assignable(&state, &category, member_id, req.scope).await?;
    let limit = req.monthly_limit.unwrap_or_default();
    let now = state.clock.now();
    let kind = req.kind.unwrap_or_default();
    let rollover_enabled = req.rollover_enabled.unwrap_or_default();
    let id: i64 = crate::db::query_scalar::<i64>(
        "INSERT INTO budget (member_id, category_id, monthly_limit, scope, kind, rollover_enabled, \
         created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $7) RETURNING id",
    )
    .bind(member_id)
    .bind(category.id)
    .bind(limit)
    .bind(req.scope.as_str())
    .bind(kind.as_str())
    .bind(rollover_enabled)
    .bind(now)
    .fetch_one(&state.db)
    .await?;
    let row = BudgetRow {
        id,
        category_id: category.id,
        monthly_limit: limit,
        scope: req.scope.as_str().to_owned(),
        kind: kind.as_str().to_owned(),
        rollover_enabled,
        created_at: now,
    };
    let body = response(&state, &row, &category, member_id).await?;
    Ok((StatusCode::CREATED, axum::Json(body)))
}

fn budget_not_found() -> AppError {
    AppError::NotFound("Budget not found".into())
}

/// The member's own envelope, or a joint one of the members they share a bank account with.
async fn get_or_throw(state: &AppState, id: i64, member_id: i64) -> AppResult<BudgetRow> {
    let own = crate::db::query_as::<BudgetRow>(&format!(
        "SELECT {COLUMNS} FROM budget WHERE id = $1 AND member_id = $2"
    ))
    .bind(id)
    .bind(member_id)
    .fetch_optional(&state.db)
    .await?;
    if let Some(own) = own {
        return Ok(own);
    }
    visible(state, member_id, Scope::Joint)
        .await?
        .into_iter()
        .find(|row| row.id == id)
        .ok_or_else(budget_not_found)
}

pub async fn update(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(req): Json<BudgetRequest>,
) -> AppResult<axum::Json<BudgetResponse>> {
    let member_id = auth.member_id;
    let mut budget = get_or_throw(&state, id, member_id).await?;
    let requested = req.category_id.unwrap_or_default();
    let moved = budget.category_id != requested;
    let category = if !moved {
        repo::categories_by_ids(&state.db, &[budget.category_id])
            .await?
            .remove(&budget.category_id)
            .ok_or_else(category_not_found)?
    } else {
        let category = categories::require(&state.db, requested, member_id).await?;
        assert_assignable(&state, &category, member_id, budget.scope()).await?;
        category
    };
    budget.category_id = category.id;
    budget.monthly_limit = req.monthly_limit.unwrap_or_default();
    budget.kind = req.kind.unwrap_or(budget.kind()).as_str().to_owned();
    budget.rollover_enabled = req.rollover_enabled.unwrap_or(budget.rollover_enabled);
    crate::db::query(
        "UPDATE budget SET member_id = COALESCE($2, member_id), \
         category_id = COALESCE($3, category_id), monthly_limit = $4, kind = $5, \
         rollover_enabled = $6, updated_at = $7 WHERE id = $1",
    )
    .bind(id)
    // An envelope belongs to the member its category is of.
    .bind(moved.then_some(member_id))
    .bind(moved.then_some(budget.category_id))
    .bind(budget.monthly_limit)
    .bind(&budget.kind)
    .bind(budget.rollover_enabled)
    .bind(state.clock.now())
    .execute(&state.db)
    .await?;
    Ok(axum::Json(
        response(&state, &budget, &category, member_id).await?,
    ))
}

pub async fn delete(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<i64>,
) -> AppResult<StatusCode> {
    get_or_throw(&state, id, auth.member_id).await?;
    crate::db::query("DELETE FROM budget WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
