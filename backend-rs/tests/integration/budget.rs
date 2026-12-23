//! Integration tests of the budget module (track T3), over HTTP.

use std::sync::Arc;

use chrono::NaiveDate;
use picsou::budget::ai_job::{
    AiCategorizer, CategorizationInput, CategorizationResult, CategoryOption, CategorySuggestion,
    Example,
};
use picsou::budget::logos::DuckDuckGo;
use picsou::ledger::accounts::{self, NewAccount};
use picsou::ledger::model::{Account, AccountType, NewTransaction};
use picsou::ledger::transactions;
use picsou::testing::{Client, TestApp, epoch};
use rust_decimal::Decimal;
use serde_json::{Value, json};

fn d(v: &str) -> Decimal {
    v.parse().unwrap()
}

fn day(v: &str) -> NaiveDate {
    v.parse().unwrap()
}

struct Ctx {
    app: TestApp,
    member: i64,
    client: Client,
}

async fn ctx() -> Ctx {
    let app = TestApp::with_admin().await;
    let (_, member) = app.create_member("alice", "password-1234").await;
    let client = app.login("alice", "password-1234").await;
    Ctx {
        app,
        member,
        client,
    }
}

impl Ctx {
    async fn account(&self, name: &str, account_type: AccountType) -> Account {
        let mut draft = NewAccount::new(self.member, name, account_type);
        draft.current_balance = d("1000");
        accounts::insert(&self.app.state.db, &draft, epoch())
            .await
            .unwrap()
    }

    async fn tx(
        &self,
        account: &Account,
        date: &str,
        amount: &str,
        label: &str,
        category: Option<i64>,
    ) -> i64 {
        let mut row = NewTransaction::new(account.id, day(date), label, d(amount));
        row.counterparty = Some(label.to_owned());
        row.category_id = category;
        transactions::insert(&self.app.state.db, &row, epoch())
            .await
            .unwrap()
            .id
    }

    async fn category(&self, name: &str, kind: &str, parent: Option<i64>) -> i64 {
        let r = self
            .client
            .post("/api/categories")
            .json(&json!({"name": name, "kind": kind, "parentId": parent}))
            .send()
            .await;
        assert_eq!(r.status, 201, "{}", r.text());
        r.json()["id"].as_i64().unwrap()
    }

    async fn get(&self, path: &str) -> Value {
        let r = self.client.get(path).send().await;
        assert_eq!(r.status, 200, "{path}: {}", r.text());
        r.json()
    }
}

fn num(v: &Value) -> String {
    v.to_string()
}

#[tokio::test]
async fn categories_are_seeded_on_first_read_and_follow_the_one_level_tree() {
    let c = ctx().await;
    let all = c.get("/api/categories").await;
    assert_eq!(all.as_array().unwrap().len(), 20);
    assert_eq!(all[0]["name"], "Courses");

    let leisure = c.category("Sorties", "EXPENSE", None).await;
    assert_eq!(c.get("/api/categories").await[20]["sortOrder"], 20);
    let cinema = c.category("Cinéma", "EXPENSE", Some(leisure)).await;
    let r = c
        .client
        .post("/api/categories")
        .json(&json!({"name": "Prime", "kind": "INCOME", "parentId": leisure}))
        .send()
        .await;
    assert_eq!(
        (r.status.as_u16(), r.json()["detail"].clone()),
        (400, json!("A sub-category must share its parent's kind"))
    );
    let r = c
        .client
        .post("/api/categories")
        .json(&json!({"name": "x", "kind": "EXPENSE", "parentId": cinema}))
        .send()
        .await;
    assert_eq!(
        r.json()["detail"],
        "Categories support a single level of nesting"
    );
    let r = c
        .client
        .put(&format!("/api/categories/{cinema}"))
        .json(&json!({"name": "x", "kind": "EXPENSE", "parentId": cinema}))
        .send()
        .await;
    assert_eq!(r.json()["detail"], "A category cannot be its own parent");
    let r = c
        .client
        .put(&format!("/api/categories/{leisure}"))
        .json(&json!({"name": "x", "kind": "INCOME"}))
        .send()
        .await;
    assert_eq!(
        r.json()["detail"],
        "A category with sub-categories cannot change kind"
    );
    let r = c
        .client
        .post("/api/categories")
        .json(&json!({"name": "x", "kind": "EXPENSE", "parentId": 999999}))
        .send()
        .await;
    assert_eq!(
        (r.status.as_u16(), r.json()["detail"].clone()),
        (404, json!("Category not found"))
    );
    let r = c
        .client
        .post("/api/categories")
        .json(&json!({"name": " "}))
        .send()
        .await;
    assert_eq!(r.status, 422);
    assert_eq!(
        r.json()["errors"],
        json!({"name": "must not be blank", "kind": "must not be null"})
    );

    let r = c
        .client
        .delete(&format!("/api/categories/{leisure}"))
        .send()
        .await;
    assert_eq!(r.status, 204);
    let all = c.get("/api/categories").await;
    let archived: Vec<_> = all
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["archived"] == true)
        .map(|x| x["id"].as_i64().unwrap())
        .collect();
    assert_eq!(archived, vec![leisure, cinema]);
    let r = c
        .client
        .post(&format!("/api/categories/{leisure}/unarchive"))
        .send()
        .await;
    assert_eq!(r.json()["archived"], false);
    assert!(
        c.get("/api/categories")
            .await
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["archived"] == false)
    );
}

#[tokio::test]
async fn categories_are_member_scoped() {
    let c = ctx().await;
    let mine = c.category("Mine", "EXPENSE", None).await;
    c.app.create_member("bob", "password-1234").await;
    let bob = c.app.login("bob", "password-1234").await;
    let r = bob
        .put(&format!("/api/categories/{mine}"))
        .json(&json!({"name": "x", "kind": "EXPENSE"}))
        .send()
        .await;
    assert_eq!(r.status, 404);
    let r = bob
        .post("/api/budgets")
        .json(&json!({"categoryId": mine, "monthlyLimit": 10}))
        .send()
        .await;
    assert_eq!(r.status, 404);
}

#[tokio::test]
async fn settings_are_created_on_first_read_and_validated() {
    let c = ctx().await;
    let s = c.get("/api/budget/settings").await;
    assert_eq!(
        s,
        json!({"cycleStartDay": 1, "paydaySnapDays": 3, "logoFetchEnabled": false, "aiAvailable": false,
        "aiMode": "AUTO_HIGH_CONFIDENCE", "aiConfidenceThreshold": 75,
        "currentCycleStart": "2026-01-01", "currentCycleEnd": "2026-01-31"})
    );
    let rows: i64 =
        picsou::db::query_scalar("SELECT COUNT(*) FROM budget_settings WHERE member_id = $1")
            .bind(c.member)
            .fetch_one(&c.app.state.db)
            .await
            .unwrap();
    assert_eq!(rows, 1);
    let r = c
        .client
        .put("/api/budget/settings")
        .json(&json!({"cycleStartDay": 25, "aiMode": "SUGGEST", "aiConfidenceThreshold": 80}))
        .send()
        .await;
    assert_eq!(r.json()["currentCycleStart"], "2025-12-25");
    assert_eq!(r.json()["currentCycleEnd"], "2026-01-24");
    for (sent, status, kept) in [
        (json!(8), 422, 3),
        (json!(0), 200, 0),
        (Value::Null, 200, 0),
    ] {
        let r = c
            .client
            .put("/api/budget/settings")
            .json(&json!({"cycleStartDay": 25, "paydaySnapDays": sent, "aiMode": "SUGGEST"}))
            .send()
            .await;
        assert_eq!(r.status, status, "{}", r.text());
        let stored = c.get("/api/budget/settings").await;
        assert_eq!(stored["paydaySnapDays"], kept, "{sent}: absent keeps it");
    }
    let r = c
        .client
        .put("/api/budget/settings")
        .json(&json!({"cycleStartDay": 29, "aiConfidenceThreshold": 101}))
        .send()
        .await;
    assert_eq!(r.status, 422);
    assert_eq!(
        r.json()["errors"],
        json!({"cycleStartDay": "must be less than or equal to 28",
        "aiMode": "must not be null", "aiConfidenceThreshold": "must be less than or equal to 100"})
    );
    let r = c
        .client
        .put("/api/budget/settings")
        .json(&json!({"aiMode": "SUGGEST"}))
        .header("Accept-Language", "fr")
        .send()
        .await;
    assert_eq!(
        r.json()["errors"]["cycleStartDay"],
        "doit être supérieur ou égal à 1"
    );
}

#[tokio::test]
async fn envelopes_score_the_current_cycle_with_refunds_rollups_and_java_scales() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let food = c.category("Food", "EXPENSE", None).await;
    let snacks = c.category("Snacks", "EXPENSE", Some(food)).await;

    let r = c
        .client
        .post("/api/budgets")
        .json(&json!({"categoryId": food, "monthlyLimit": 400.0}))
        .send()
        .await;
    assert_eq!(r.status, 201);
    let created = r.json();
    assert_eq!(
        (
            num(&created["spent"]),
            num(&created["percent"]),
            num(&created["remaining"])
        ),
        ("0".into(), "0.0000".into(), "400.0".into())
    );
    assert_eq!(created["rollup"], true);
    let id = created["id"].as_i64().unwrap();

    c.tx(&checking, "2026-01-05", "-123.45", "Shop", Some(food))
        .await;
    c.tx(&checking, "2026-01-06", "-100", "Chips", Some(snacks))
        .await;
    c.tx(&checking, "2026-01-07", "20", "Refund", Some(food))
        .await;
    c.tx(&checking, "2025-12-31", "-999", "Last month", Some(food))
        .await;
    let hidden = c.account("Copy", AccountType::Checking).await;
    picsou::db::query("UPDATE account SET hidden = true WHERE id = $1")
        .bind(hidden.id)
        .execute(&c.app.state.db)
        .await
        .unwrap();
    c.tx(&hidden, "2026-01-05", "-500", "Dup", Some(food)).await;

    let b = &c.get("/api/budgets").await[0];
    assert_eq!(num(&b["spent"]), "203.45000000");
    assert_eq!(num(&b["monthlyLimit"]), "400.00");
    assert_eq!(num(&b["remaining"]), "196.55000000");
    assert_eq!(num(&b["percent"]), "50.8600");
    assert_eq!(b["overBudget"], false);

    let r = c
        .client
        .put(&format!("/api/budgets/{id}"))
        .json(&json!({"categoryId": food, "monthlyLimit": 150.5}))
        .send()
        .await;
    assert_eq!(num(&r.json()["monthlyLimit"]), "150.5");
    assert_eq!(r.json()["overBudget"], true);

    let r = c
        .client
        .post("/api/budgets")
        .json(&json!({"categoryId": snacks, "monthlyLimit": 10}))
        .send()
        .await;
    assert_eq!(
        r.json()["detail"],
        "This category's parent already has a budget"
    );
    let r = c
        .client
        .post("/api/budgets")
        .json(&json!({"categoryId": food, "monthlyLimit": 10}))
        .send()
        .await;
    assert_eq!(
        r.json()["detail"],
        "A budget already exists for this category"
    );
    let r = c
        .client
        .post("/api/budgets")
        .json(&json!({"categoryId": food, "monthlyLimit": -1}))
        .send()
        .await;
    assert_eq!(
        r.json()["errors"],
        json!({"monthlyLimit": "must be greater than or equal to 0"})
    );

    assert_eq!(
        c.client
            .delete(&format!("/api/budgets/{id}"))
            .send()
            .await
            .status,
        204
    );
    let r = c
        .client
        .post("/api/budgets")
        .json(&json!({"categoryId": snacks, "monthlyLimit": 10}))
        .send()
        .await;
    assert_eq!(r.status, 201);
    let r = c
        .client
        .post("/api/budgets")
        .json(&json!({"categoryId": food, "monthlyLimit": 10}))
        .send()
        .await;
    assert_eq!(
        r.json()["detail"],
        "A sub-category of this category already has a budget"
    );
    assert_eq!(
        c.client.delete("/api/budgets/424242").send().await.json()["detail"],
        "Budget not found"
    );
}

#[tokio::test]
async fn budget_totals_only_include_the_members_visible_non_neutral_rows() {
    let c = ctx().await;
    let visible = c.account("Visible", AccountType::Checking).await;
    let hidden = c.account("Hidden", AccountType::Checking).await;
    let deleted = c.account("Deleted", AccountType::Savings).await;
    let (_, other) = c.app.create_member("second", "password-1234").await;
    let foreign = accounts::insert(
        &c.app.state.db,
        &NewAccount::new(other, "Other", AccountType::Checking),
        epoch(),
    )
    .await
    .unwrap();
    for account in [&hidden, &deleted, &foreign] {
        c.tx(account, "2026-01-03", "-99", "Excluded", None).await;
    }
    let db = &c.app.state.db;
    picsou::db::query("UPDATE account SET hidden = true WHERE id = $1")
        .bind(hidden.id)
        .execute(db)
        .await
        .unwrap();
    picsou::db::query("UPDATE account SET deleted_at = $1 WHERE id = $2")
        .bind(epoch())
        .bind(deleted.id)
        .execute(db)
        .await
        .unwrap();
    let mut neutral = NewTransaction::new(visible.id, day("2026-01-03"), "Copy", d("-50"));
    neutral.budget_neutral = true;
    transactions::insert(db, &neutral, epoch()).await.unwrap();
    c.tx(&visible, "2026-01-03", "-12.34", "Purchase", None)
        .await;

    for path in ["/api/cashflow", "/api/cashflow/flow"] {
        assert_eq!(num(&c.get(path).await["expense"]), "12.34000000", "{path}");
    }
    let spending = c.get("/api/spending/by-category").await;
    assert_eq!(num(&spending["totalExpense"]), "12.34000000");
    assert_eq!(spending["categories"][0]["count"], 1);
    assert_eq!(
        num(&c.get("/api/allocation").await["totalStock"]),
        "1000.00000000"
    );
}

#[tokio::test]
async fn cashflow_splits_uncategorized_rows_by_sign_excludes_transfers_and_buckets_per_cycle() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let transfer = c.category("Move", "TRANSFER", None).await;
    c.tx(&checking, "2026-01-02", "2000", "Salary", None).await;
    c.tx(&checking, "2026-01-03", "-500", "Rent", None).await;
    c.tx(
        &checking,
        "2026-01-04",
        "-300",
        "To savings",
        Some(transfer),
    )
    .await;
    c.tx(&checking, "2025-12-10", "-50", "December", None).await;

    let cf = c.get("/api/cashflow").await;
    assert_eq!(
        (cf["from"].clone(), cf["to"].clone()),
        (json!("2026-01-01"), json!("2026-01-31"))
    );
    assert_eq!(
        (num(&cf["income"]), num(&cf["expense"]), num(&cf["net"])),
        (
            "2000.00000000".into(),
            "500.00000000".into(),
            "1500.00000000".into()
        )
    );
    assert_eq!(cf["series"].as_array().unwrap().len(), 1);
    assert_eq!(cf["series"][0]["label"], "2026-01");

    let past = c.get("/api/cashflow?period=CYCLE&anchor=2025-12-20").await;
    assert_eq!(past["from"], "2025-12-01");
    assert_eq!(num(&past["expense"]), "50.00000000");
    let ytd = c.get("/api/cashflow?period=YTD&anchor=2025-12-31").await;
    assert_eq!(
        (ytd["from"].clone(), ytd["to"].clone()),
        (json!("2025-01-01"), json!("2025-12-31"))
    );
    assert_eq!(ytd["series"].as_array().unwrap().len(), 12);

    let r = c.client.get("/api/cashflow?period=MONTH").send().await;
    assert_eq!(
        (r.status.as_u16(), r.json()["detail"].clone()),
        (400, json!("Failed to convert 'period' with value: 'MONTH'"))
    );
    let r = c.client.get("/api/cashflow?anchor=nope").send().await;
    assert_eq!(
        r.json()["detail"],
        "Failed to convert 'anchor' with value: 'nope'"
    );
}

fn node<'a>(flow: &'a Value, key: &str) -> Option<(&'a Value, Decimal)> {
    let index = flow["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .position(|n| n["key"] == key)?;
    let link = flow["links"].as_array().unwrap().iter().find(|l| {
        (l["source"] == index || l["target"] == index) && flow["nodes"][index]["type"] != "HUB"
    })?;
    Some((&flow["nodes"][index], d(&num(&link["value"]))))
}

#[tokio::test]
async fn cashflow_buckets_are_named_after_the_month_the_cycle_ends_in() {
    let c = ctx().await;
    let r = c
        .client
        .put("/api/budget/settings")
        .json(&json!({"cycleStartDay": 26, "aiMode": "SUGGEST", "aiConfidenceThreshold": 75}))
        .send()
        .await;
    assert_eq!(r.json()["currentCycleStart"], "2025-12-26");

    // 2026-01-15 is in the cycle of 2025-12-26 to 2026-01-25.
    let cf = c.get("/api/cashflow").await;
    assert_eq!(cf["from"], "2025-12-26");
    assert_eq!(cf["series"][0]["label"], "2026-01");
}

#[tokio::test]
async fn a_refund_in_an_expense_category_lowers_the_spending_and_is_no_income() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let health = c.category("Health", "EXPENSE", None).await;
    let salary = c.category("Pay", "INCOME", None).await;
    c.tx(&checking, "2026-01-03", "-100", "Dentist", Some(health))
        .await;
    c.tx(&checking, "2026-01-05", "40", "Insurer", Some(health))
        .await;

    let cf = c.get("/api/cashflow").await;
    for figures in [&cf, &cf["series"][0]] {
        assert_eq!(d(&num(&figures["income"])), d("0"));
        assert_eq!(d(&num(&figures["expense"])), d("60"));
        assert_eq!(d(&num(&figures["net"])), d("-60"));
    }
    let spending = c.get("/api/spending/by-category").await;
    assert_eq!(d(&num(&spending["totalExpense"])), d("60"));
    assert_eq!(spending["categories"].as_array().unwrap().len(), 1);
    assert_eq!(d(&num(&spending["categories"][0]["amount"])), d("60"));
    assert_eq!(d(&num(&spending["categories"][0]["share"])), d("1"));
    let flow = c.get("/api/cashflow/flow").await;
    assert_eq!(d(&num(&flow["income"])), d("0"));
    assert_eq!(d(&num(&flow["expense"])), d("60"));
    let key = format!("cat:{health}");
    let (health_node, value) = node(&flow, &key).unwrap();
    assert_eq!((&health_node["type"], value), (&json!("EXPENSE"), d("60")));

    // Credits in an INCOME category, or in none, stay income.
    c.tx(&checking, "2026-01-06", "2000", "Salary", Some(salary))
        .await;
    c.tx(&checking, "2026-01-07", "5", "Unknown", None).await;
    let cf = c.get("/api/cashflow").await;
    assert_eq!(d(&num(&cf["income"])), d("2005"));
    assert_eq!(d(&num(&cf["expense"])), d("60"));
}

#[tokio::test]
async fn refunds_above_the_spending_of_their_category_become_income() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let shopping = c.category("Shop", "EXPENSE", None).await;
    let food = c.category("Food", "EXPENSE", None).await;
    // The refund comes one cycle after the purchase, with 20 more.
    c.tx(&checking, "2025-12-20", "-80", "Shoes", Some(shopping))
        .await;
    c.tx(&checking, "2026-01-05", "100", "Return", Some(shopping))
        .await;
    c.tx(&checking, "2026-01-06", "-30", "Market", Some(food))
        .await;

    let query = "period=CUSTOM&from=2025-12-01&to=2026-01-31";
    let cf = c.get(&format!("/api/cashflow?{query}")).await;
    let flow = c.get(&format!("/api/cashflow/flow?{query}")).await;
    for figures in [&cf, &flow] {
        assert_eq!(d(&num(&figures["income"])), d("20"));
        assert_eq!(d(&num(&figures["expense"])), d("30"));
        assert_eq!(d(&num(&figures["net"])), d("-10"));
    }
    let key = format!("cat:{shopping}");
    let (shop_node, value) = node(&flow, &key).unwrap();
    assert_eq!((&shop_node["type"], value), (&json!("INCOME"), d("20")));
    let spending = c.get(&format!("/api/spending/by-category?{query}")).await;
    assert_eq!(d(&num(&spending["totalExpense"])), d("30"));
    assert_eq!(spending["categories"].as_array().unwrap().len(), 1);

    // Each cycle nets its own rows, and none goes below zero.
    let sides: Vec<_> = cf["series"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (d(&num(&b["income"])), d(&num(&b["expense"]))))
        .collect();
    assert_eq!(sides, [(d("0"), d("80")), (d("100"), d("30"))]);
}

#[tokio::test]
async fn a_refund_is_weighed_by_the_personal_share_and_the_account_ownership() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let joint = c.account("Joint", AccountType::Checking).await;
    picsou::db::query(
        "INSERT INTO account_ownership (account_id, member_id, share_percent, created_at, updated_at) \
         VALUES ($1, $2, 50, now(), now())",
    )
    .bind(joint.id)
    .bind(c.member)
    .execute(&c.app.state.db)
    .await
    .unwrap();
    let health = c.category("Health", "EXPENSE", None).await;
    c.tx(&checking, "2026-01-03", "-100", "Dentist", Some(health))
        .await;
    c.tx(&joint, "2026-01-04", "40", "Insurer", Some(health))
        .await;
    c.tx(&checking, "2026-01-05", "30", "Top-up", Some(health))
        .await;
    picsou::db::query(
        "UPDATE \"transaction\" SET personal_share_percent = 10 WHERE description = 'Top-up'",
    )
    .execute(&c.app.state.db)
    .await
    .unwrap();

    // 100 - 40 x 50 % - 30 x 10 %
    let cf = c.get("/api/cashflow").await;
    assert_eq!(d(&num(&cf["expense"])), d("77"));
    assert_eq!(d(&num(&cf["income"])), d("0"));
}

#[tokio::test]
async fn flow_balances_the_hub_with_savings_and_unspent() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let livret = c.account("Livret A", AccountType::LivretA).await;
    let transfer = c.category("Move", "TRANSFER", None).await;
    let salary = c.category("Pay", "INCOME", None).await;
    c.tx(&checking, "2026-01-02", "2000", "Salary", Some(salary))
        .await;
    c.tx(&checking, "2026-01-03", "-500", "Rent", None).await;
    c.tx(&checking, "2026-01-04", "-300", "To livret", Some(transfer))
        .await;
    c.tx(
        &livret,
        "2026-01-04",
        "300",
        "From checking",
        Some(transfer),
    )
    .await;

    let f = c.get("/api/cashflow/flow").await;
    let types: Vec<_> = f["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["type"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        types,
        vec!["INCOME", "HUB", "EXPENSE", "SAVINGS", "UNSPENT"]
    );
    assert_eq!(f["nodes"][3]["key"], format!("acct:{}", livret.id));
    assert_eq!(f["nodes"][3]["assetClass"], "SAVINGS");
    assert_eq!(f["nodes"][2]["key"], "__expense_uncat__");
    assert!(f["nodes"][1].get("label").is_none());
    assert_eq!(num(&f["saved"]), "300.00000000");
    assert_eq!(num(&f["transferredOut"]), "0");
    let unspent = f["links"].as_array().unwrap().last().unwrap();
    assert_eq!(num(&unspent["value"]), "1200.00000000");

    let empty = c.get("/api/cashflow/flow?anchor=2024-06-01").await;
    assert_eq!(empty["nodes"], json!([]));
    assert_eq!(num(&empty["income"]), "0");
}

#[tokio::test]
async fn flow_balances_multi_livret_withdrawal_and_deposit_with_negative_net() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let ldds = c.account("LDDS", AccountType::Ldds).await;
    let lep = c.account("LEP", AccountType::Lep).await;
    let transfer = c.category("Move", "TRANSFER", None).await;
    let salary = c.category("Pay", "INCOME", None).await;
    let housing = c.category("Housing", "EXPENSE", None).await;

    c.tx(&checking, "2026-01-02", "2400", "Salary", Some(salary))
        .await;
    c.tx(&checking, "2026-01-05", "-2550.25", "Rent", Some(housing))
        .await;
    c.tx(&ldds, "2026-01-10", "-1500", "To checking", Some(transfer))
        .await;
    c.tx(&checking, "2026-01-10", "1500", "LDDS", Some(transfer))
        .await;
    c.tx(&checking, "2026-01-12", "-800", "To LEP", Some(transfer))
        .await;
    c.tx(&lep, "2026-01-12", "800", "Checking", Some(transfer))
        .await;

    let f = c.get("/api/cashflow/flow").await;
    let types: Vec<_> = f["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["type"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        types,
        vec![
            "INCOME",
            "WITHDRAWAL",
            "HUB",
            "EXPENSE",
            "SAVINGS",
            "UNSPENT"
        ]
    );
    assert_eq!(f["nodes"][1]["key"], format!("acct:{}", ldds.id));
    assert_eq!(f["nodes"][1]["assetClass"], "SAVINGS");
    assert_eq!(f["nodes"][4]["key"], format!("acct:{}", lep.id));
    assert_eq!(f["nodes"][4]["assetClass"], "SAVINGS");

    assert_eq!(d(&num(&f["income"])), d("2400"));
    assert_eq!(d(&num(&f["expense"])), d("2550.25"));
    assert_eq!(d(&num(&f["net"])), d("-150.25"));
    assert_eq!(d(&num(&f["withdrawn"])), d("1500"));
    assert_eq!(d(&num(&f["saved"])), d("800"));
    assert_eq!(d(&num(&f["transferredIn"])), d("0"));
    assert_eq!(d(&num(&f["transferredOut"])), d("0"));

    let links = f["links"].as_array().unwrap();
    let into_hub: Decimal = links
        .iter()
        .filter(|l| l["target"].as_u64() == Some(2))
        .map(|l| d(&num(&l["value"])))
        .sum();
    let out_of_hub: Decimal = links
        .iter()
        .filter(|l| l["source"].as_u64() == Some(2))
        .map(|l| d(&num(&l["value"])))
        .sum();
    assert_eq!(into_hub, d("3900"));
    assert_eq!(out_of_hub, d("3900"));
    let unspent = links.last().unwrap();
    assert_eq!(d(&num(&unspent["value"])), d("549.75"));
}

#[tokio::test]
async fn flow_caps_expense_nodes_and_rolls_the_tail_into_more() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    for i in 1..=10 {
        let cat = c.category(&format!("C{i}"), "EXPENSE", None).await;
        c.tx(
            &checking,
            "2026-01-05",
            &format!("-{}", i * 10),
            "x",
            Some(cat),
        )
        .await;
    }
    let f = c.get("/api/cashflow/flow").await;
    let expense: Vec<_> = f["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["type"] == "EXPENSE")
        .collect();
    assert_eq!(expense.len(), 8);
    assert_eq!(expense[7]["key"], "__expense_more__");
    let more = f["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["target"].as_u64() == Some(1 + 1 + 7))
        .unwrap();
    assert_eq!(num(&more["value"]), "60.00000000");
}

#[tokio::test]
async fn spending_ranks_leaves_with_parents_and_drills_a_subtree() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let food = c.category("Food", "EXPENSE", None).await;
    let snacks = c.category("Snacks", "EXPENSE", Some(food)).await;
    let drinks = c.category("Drinks", "EXPENSE", Some(food)).await;
    c.tx(&checking, "2026-01-05", "-30", "a", Some(food)).await;
    c.tx(&checking, "2026-01-06", "-60", "b", Some(snacks))
        .await;
    c.tx(&checking, "2026-01-07", "-10", "c", None).await;
    c.tx(&checking, "2026-01-08", "50", "income", None).await;

    let s = c.get("/api/spending/by-category").await;
    assert_eq!(num(&s["totalExpense"]), "100.00000000");
    let cats = s["categories"].as_array().unwrap();
    assert_eq!(cats.len(), 3);
    assert_eq!(cats[0]["categoryId"], snacks);
    assert_eq!(cats[0]["parentId"], food);
    assert_eq!(num(&cats[0]["share"]), "0.6000");
    assert!(cats[1].get("parentId").is_none());
    assert!(cats[2].get("categoryId").is_none());

    let detail = c.get(&format!("/api/spending/category/{food}")).await;
    assert_eq!(num(&detail["total"]), "-90.00000000");
    assert_eq!(detail["count"], 2);
    assert_eq!(detail["transactions"][0]["categoryName"], "Snacks");
    let children = detail["children"].as_array().unwrap();
    assert_eq!(children[0]["categoryId"], snacks);
    assert_eq!(
        (num(&children[1]["total"]), children[1]["count"].clone()),
        ("0".into(), json!(0))
    );
    assert_eq!(children[1]["categoryId"], drinks);
    assert_eq!(
        c.client
            .get("/api/spending/category/999999")
            .send()
            .await
            .status,
        404
    );
}

#[tokio::test]
async fn spending_parent_with_direct_and_children_drills_subtree_and_direct_only() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let loisirs = c.category("Loisirs", "EXPENSE", None).await;
    let sport = c.category("Sport", "EXPENSE", Some(loisirs)).await;
    let cinema = c.category("Cinéma", "EXPENSE", Some(loisirs)).await;
    let credit = c.category("Crédit", "EXPENSE", None).await;
    let sante = c.category("Santé", "EXPENSE", None).await;
    let _pharma = c.category("Pharmacie", "EXPENSE", Some(sante)).await;

    c.tx(&checking, "2026-01-03", "-30", "FNAC", Some(loisirs))
        .await;
    c.tx(&checking, "2026-01-04", "-20", "BILLET", Some(loisirs))
        .await;
    c.tx(&checking, "2026-01-05", "-60", "BASIC FIT", Some(sport))
        .await;
    c.tx(&checking, "2026-01-06", "-40", "UGC", Some(cinema))
        .await;
    c.tx(&checking, "2026-01-07", "-120", "PRET", Some(credit))
        .await;
    c.tx(&checking, "2026-01-08", "-25", "MEDECIN", Some(sante))
        .await;
    c.tx(&checking, "2026-01-02", "1000", "SALAIRE", None).await;

    // Breakdown stays leaf-scoped (no double-counting), totalExpense = 295.
    let by_cat = c.get("/api/spending/by-category").await;
    assert_eq!(num(&by_cat["totalExpense"]), "295.00000000");
    let cats = by_cat["categories"].as_array().unwrap();
    assert_eq!(cats.len(), 5);
    assert_eq!(cats[0]["categoryId"], credit);
    assert_eq!(cats[1]["categoryId"], sport);
    assert_eq!(cats[1]["parentId"], loisirs);
    assert_eq!(cats[2]["categoryId"], loisirs);
    assert!(cats[2].get("parentId").is_none());
    assert_eq!(num(&cats[2]["amount"]), "50.00000000");
    assert_eq!(cats[2]["count"], 2);
    assert_eq!(cats[3]["categoryId"], cinema);
    assert_eq!(cats[3]["parentId"], loisirs);
    assert_eq!(cats[4]["categoryId"], sante);

    // Sankey flow sums to the exact same 295 without duplicating any category node.
    let flow = c.get("/api/cashflow/flow").await;
    assert_eq!(num(&flow["expense"]), "295.00000000");
    let expense_keys: Vec<_> = flow["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["type"] == "EXPENSE")
        .map(|n| n["key"].as_str().unwrap())
        .collect();
    assert_eq!(expense_keys.len(), 5);
    let unique_keys: std::collections::HashSet<_> = expense_keys.iter().copied().collect();
    assert_eq!(unique_keys.len(), 5);

    // Parent drill (default direct=false): includes parent direct + all children, plus directTotal/directCount.
    let subtree = c.get(&format!("/api/spending/category/{loisirs}")).await;
    assert_eq!(num(&subtree["total"]), "-150.00000000");
    assert_eq!(subtree["count"], 4);
    assert_eq!(num(&subtree["directTotal"]), "-50.00000000");
    assert_eq!(subtree["directCount"], 2);
    assert_eq!(subtree["children"].as_array().unwrap().len(), 2);

    // Parent direct-only drill (?direct=true): returns ONLY the 2 direct parent transactions.
    let direct = c
        .get(&format!("/api/spending/category/{loisirs}?direct=true"))
        .await;
    assert_eq!(num(&direct["total"]), "-50.00000000");
    assert_eq!(direct["count"], 2);
    assert!(direct["children"].as_array().unwrap().is_empty());
    assert!(direct.get("directTotal").is_none());
    assert!(direct.get("directCount").is_none());
    let direct_txs = direct["transactions"].as_array().unwrap();
    assert_eq!(direct_txs.len(), 2);
    assert!(direct_txs.iter().all(|tx| tx["categoryId"] == loisirs));

    // A leaf category never reports directTotal/directCount.
    let leaf = c.get(&format!("/api/spending/category/{credit}")).await;
    assert!(leaf.get("directTotal").is_none());
    assert!(leaf.get("directCount").is_none());

    // Invalid direct query param is rejected with 400.
    assert_eq!(
        c.client
            .get(&format!("/api/spending/category/{loisirs}?direct=invalid"))
            .send()
            .await
            .status,
        400
    );

    // Member isolation: another member cannot read this category with direct=true.
    c.app.create_member("bob", "password-1234").await;
    let bob = c.app.login("bob", "password-1234").await;
    assert_eq!(
        bob.get(&format!("/api/spending/category/{loisirs}?direct=true"))
            .send()
            .await
            .status,
        404
    );
}

#[tokio::test]
async fn allocation_caps_pockets_at_the_parent_balance_and_skips_excluded_parents() {
    let c = ctx().await;
    let wallet = c.account("Wallet", AccountType::Checking).await;
    let other = c.account("Other", AccountType::Other).await;
    // The two savings pockets exceed the wallet's balance. The third belongs to a class
    // outside the allocation and cannot add stock of its own.
    for (name, parent) in [("A", wallet.id), ("B", wallet.id), ("C", other.id)] {
        let mut pocket = NewAccount::new(c.member, name, AccountType::Savings);
        pocket.current_balance = d("700");
        pocket.parent_account_id = Some(parent);
        accounts::insert(&c.app.state.db, &pocket, epoch())
            .await
            .unwrap();
    }

    let allocation = c.get("/api/allocation").await;
    assert_eq!(d(&num(&allocation["totalStock"])), d("1000"));
    let stock = &allocation["stock"];
    assert_eq!(stock[1]["assetClass"], "SAVINGS");
    assert_eq!(d(&num(&stock[1]["amount"])), d("1000"));
}

#[tokio::test]
async fn allocation_groups_stock_by_class_and_counts_incoming_transfers() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let livret = c.account("Livret", AccountType::LivretA).await;
    c.account("House", AccountType::RealEstate).await;
    let transfer = c.category("Move", "TRANSFER", None).await;
    c.tx(&checking, "2026-01-04", "-300", "out", Some(transfer))
        .await;
    c.tx(&livret, "2026-01-04", "300", "in", Some(transfer))
        .await;
    c.tx(&livret, "2026-01-05", "200", "in", Some(transfer))
        .await;
    let a = c.get("/api/allocation").await;
    let classes: Vec<_> = a["stock"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["assetClass"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(classes, vec!["CURRENT", "SAVINGS"]);
    assert_eq!(num(&a["stock"][0]["percent"]), "50.00");
    assert_eq!(a["contributions"].as_array().unwrap().len(), 1);
    assert_eq!(num(&a["totalContributions"]), "500.00000000");
    assert_eq!(a["contributions"][0]["accountId"], livret.id);
}

#[tokio::test]
async fn a_learned_rule_is_found_again_whatever_the_case_of_its_accents() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let food = c.category("Food", "EXPENSE", None).await;
    let upper = c
        .tx(&checking, "2026-01-02", "-12.00", "ÉPICERIE DU COIN", None)
        .await;
    let lower = c
        .tx(&checking, "2026-01-03", "-8.00", "épicerie du coin", None)
        .await;

    for id in [upper, lower] {
        let r = c
            .client
            .put(&format!("/api/transactions/{id}/category"))
            .json(&json!({"categoryId": food, "createRule": true}))
            .send()
            .await;
        assert_eq!(r.status, 204);
    }

    let rules = c.get("/api/categorization-rules").await;
    assert_eq!(rules.as_array().unwrap().len(), 1, "{rules}");
}

#[tokio::test]
async fn manual_categorization_learns_a_rule_and_never_overrides_a_manual_choice() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let subs = c.category("Subs", "EXPENSE", None).await;
    let other = c.category("Other", "EXPENSE", None).await;
    let first = c
        .tx(&checking, "2026-01-02", "-9.99", "NETFLIX", None)
        .await;
    let second = c
        .tx(&checking, "2026-01-03", "-9.99", "NETFLIX", None)
        .await;
    let manual = c
        .tx(&checking, "2026-01-04", "-9.99", "NETFLIX", None)
        .await;
    let r = c
        .client
        .put(&format!("/api/transactions/{manual}/category"))
        .json(&json!({"categoryId": other}))
        .send()
        .await;
    assert_eq!(r.status, 204);

    let r = c
        .client
        .put(&format!("/api/transactions/{first}/category"))
        .json(&json!({"categoryId": subs, "createRule": true}))
        .send()
        .await;
    assert_eq!(r.status, 204);
    let rules = c.get("/api/categorization-rules").await;
    assert_eq!(rules[0]["source"], "AUTO");
    assert_eq!(rules[0]["matchType"], "COUNTERPARTY");
    let tx_cat = |id: i64| {
        let db = c.app.state.db.clone();
        async move {
            picsou::db::query_scalar::<Option<i64>>(
                "SELECT category_id FROM \"transaction\" WHERE id = $1",
            )
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap()
        }
    };
    assert_eq!(tx_cat(second).await, Some(subs));
    assert_eq!(tx_cat(manual).await, Some(other));
    assert!(
        c.get("/api/transactions/uncategorized")
            .await
            .as_array()
            .unwrap()
            .is_empty()
    );

    let r = c
        .client
        .put("/api/transactions/999999/category")
        .json(&json!({"categoryId": subs}))
        .send()
        .await;
    assert_eq!(r.json()["detail"], "Transaction not found");
    let r = c
        .client
        .put(&format!("/api/transactions/{first}/category"))
        .json(&json!({}))
        .send()
        .await;
    assert_eq!(
        r.json()["errors"],
        json!({"categoryId": "must not be null"})
    );
}

#[tokio::test]
async fn rules_crud_preview_and_recategorize() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let food = c.category("Food", "EXPENSE", None).await;
    c.tx(&checking, "2026-01-02", "-12", "CARREFOUR CITY 12", None)
        .await;
    c.tx(&checking, "2026-01-03", "-5", "Bakery", None).await;

    let p = c
        .client
        .post("/api/categorization-rules/preview")
        .json(&json!({"matchType": "KEYWORD", "pattern": "  carrefour "}))
        .send()
        .await
        .json();
    assert_eq!(p["matchCount"], 1);
    assert_eq!(p["transactions"][0]["date"], "2026-01-02");

    let r = c.client.post("/api/categorization-rules").json(&json!({"matchType": "KEYWORDS_ALL", "pattern": " city carrefour ", "categoryId": food})).send().await;
    assert_eq!(r.status, 201);
    let rule = r.json();
    assert_eq!(
        (
            rule["pattern"].clone(),
            rule["priority"].clone(),
            rule["source"].clone()
        ),
        (json!("city carrefour"), json!(0), json!("USER"))
    );
    let id = rule["id"].as_i64().unwrap();
    let r = c
        .client
        .post("/api/categorization-rules/recategorize")
        .send()
        .await
        .json();
    assert_eq!(r, json!({"categorized": 1}));
    assert_eq!(
        c.get("/api/transactions/uncategorized")
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let r = c.client.put(&format!("/api/categorization-rules/{id}")).json(&json!({"matchType": "KEYWORD", "pattern": "bakery", "categoryId": food, "priority": 5})).send().await;
    assert_eq!(r.json()["priority"], 5);
    assert_eq!(
        c.client
            .delete(&format!("/api/categorization-rules/{id}"))
            .send()
            .await
            .status,
        204
    );
    let r = c
        .client
        .delete(&format!("/api/categorization-rules/{id}"))
        .send()
        .await;
    assert_eq!(r.json()["detail"], "Categorization rule not found");
    let r = c
        .client
        .post("/api/categorization-rules")
        .json(&json!({"pattern": ""}))
        .send()
        .await;
    assert_eq!(r.status, 422);
}

#[tokio::test]
async fn rules_report_matched_count_across_match_types_and_isolate_members() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let hidden = c.account("Hidden", AccountType::Checking).await;
    picsou::db::query("UPDATE account SET hidden = true WHERE id = $1")
        .bind(hidden.id)
        .execute(&c.app.state.db)
        .await
        .unwrap();
    let archived = c.account("Archived", AccountType::Checking).await;
    picsou::db::query("UPDATE account SET status = 'ARCHIVED' WHERE id = $1")
        .bind(archived.id)
        .execute(&c.app.state.db)
        .await
        .unwrap();

    let food = c.category("Food", "EXPENSE", None).await;
    let subs = c.category("Subs", "EXPENSE", None).await;

    // Visible transactions: categorized (manual and auto), uncategorized, and merchant_label-only.
    let manual_netflix = c
        .tx(&checking, "2026-01-02", "-13.99", "NETFLIX", None)
        .await;
    let r = c
        .client
        .put(&format!("/api/transactions/{manual_netflix}/category"))
        .json(&json!({"categoryId": subs}))
        .send()
        .await;
    assert_eq!(r.status, 204);

    c.tx(
        &checking,
        "2026-01-03",
        "-25.00",
        "CARREFOUR CITY 12",
        Some(food),
    )
    .await;
    c.tx(&checking, "2026-01-04", "-18.00", "CARREFOUR MARKET", None)
        .await;
    let mut merchant_only =
        NewTransaction::new(checking.id, day("2026-01-05"), "CB 4242 PARIS", d("-6.50"));
    merchant_only.merchant_label = Some("Boulangerie Artisanale".to_owned());
    transactions::insert(&c.app.state.db, &merchant_only, epoch())
        .await
        .unwrap();

    // Non-matching / excluded rows: hidden account, archived account, budget-neutral row.
    c.tx(&hidden, "2026-01-06", "-13.99", "NETFLIX", None).await;
    c.tx(&archived, "2026-01-07", "-13.99", "NETFLIX", None)
        .await;
    let mut neutral = NewTransaction::new(checking.id, day("2026-01-08"), "NETFLIX", d("-13.99"));
    neutral.counterparty = Some("NETFLIX".to_owned());
    neutral.budget_neutral = true;
    transactions::insert(&c.app.state.db, &neutral, epoch())
        .await
        .unwrap();

    // Second member's matching transactions must never leak into Alice's counts.
    let (_, bob_member) = c.app.create_member("bob", "password-1234").await;
    let bob_account = accounts::insert(
        &c.app.state.db,
        &NewAccount::new(bob_member, "Bob Checking", AccountType::Checking),
        epoch(),
    )
    .await
    .unwrap();
    c.tx(&bob_account, "2026-01-09", "-13.99", "NETFLIX", None)
        .await;
    c.tx(
        &bob_account,
        "2026-01-10",
        "-40.00",
        "CARREFOUR CITY 99",
        None,
    )
    .await;

    // Create rules covering all four match types plus an unused rule (0 matches).
    let r1 = c
        .client
        .post("/api/categorization-rules")
        .json(&json!({"matchType": "COUNTERPARTY", "pattern": "netflix", "categoryId": subs, "priority": 10}))
        .send()
        .await;
    assert_eq!(r1.status, 201);
    assert_eq!(r1.json()["matchedCount"], 1);

    let r2 = c
        .client
        .post("/api/categorization-rules")
        .json(&json!({"matchType": "KEYWORD", "pattern": "carrefour", "categoryId": food, "priority": 5}))
        .send()
        .await;
    assert_eq!(r2.status, 201);
    assert_eq!(r2.json()["matchedCount"], 2);

    let r3 = c
        .client
        .post("/api/categorization-rules")
        .json(&json!({"matchType": "KEYWORDS_ALL", "pattern": "city carrefour", "categoryId": food, "priority": 3}))
        .send()
        .await;
    assert_eq!(r3.status, 201);
    assert_eq!(r3.json()["matchedCount"], 1);

    let r4 = c
        .client
        .post("/api/categorization-rules")
        .json(&json!({"matchType": "KEYWORDS_ANY", "pattern": "boulangerie netflix", "categoryId": food, "priority": 2}))
        .send()
        .await;
    assert_eq!(r4.status, 201);
    assert_eq!(r4.json()["matchedCount"], 2);

    let r5 = c
        .client
        .post("/api/categorization-rules")
        .json(&json!({"matchType": "KEYWORD", "pattern": "never-matches", "categoryId": food, "priority": 1}))
        .send()
        .await;
    assert_eq!(r5.status, 201);
    let unused_id = r5.json()["id"].as_i64().unwrap();
    assert_eq!(r5.json()["matchedCount"], 0);

    let listed = c.get("/api/categorization-rules").await;
    let counts: Vec<(String, i64)> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["pattern"].as_str().unwrap().to_owned(),
                r["matchedCount"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        counts,
        vec![
            ("netflix".to_owned(), 1),
            ("carrefour".to_owned(), 2),
            ("city carrefour".to_owned(), 1),
            ("boulangerie netflix".to_owned(), 2),
            ("never-matches".to_owned(), 0),
        ]
    );

    // Updating a rule recomputes matchedCount immediately.
    let updated = c
        .client
        .put(&format!("/api/categorization-rules/{unused_id}"))
        .json(&json!({"matchType": "KEYWORD", "pattern": "boulangerie", "categoryId": food, "priority": 1}))
        .send()
        .await;
    assert_eq!(updated.status, 200);
    assert_eq!(updated.json()["matchedCount"], 1);
}

#[tokio::test]
async fn search_skips_hidden_accounts_unless_asked_and_requires_the_range() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let hidden = c.account("Hidden", AccountType::Checking).await;
    picsou::db::query("UPDATE account SET hidden = true WHERE id = $1")
        .bind(hidden.id)
        .execute(&c.app.state.db)
        .await
        .unwrap();
    c.tx(&checking, "2026-01-02", "-1", "a", None).await;
    c.tx(&hidden, "2026-01-03", "-2", "b", None).await;
    let all = c
        .get("/api/transactions?from=2026-01-01&to=2026-01-31")
        .await;
    assert_eq!(all.as_array().unwrap().len(), 1);
    let one = c
        .get(&format!(
            "/api/transactions?from=2026-01-01&to=2026-01-31&accountId={}",
            hidden.id
        ))
        .await;
    assert_eq!(one[0]["accountName"], "Hidden");
    let r = c.client.get("/api/transactions?to=2026-01-31").send().await;
    assert_eq!(
        (r.status.as_u16(), r.json()["detail"].clone()),
        (400, json!("Required parameter 'from' is not present."))
    );
}

/// #838: a hidden account (often a second connector's copy of a bank account) counts nowhere in
/// the budget, so its rows stay out of the review queue, the rule preview and the rule pass.
#[tokio::test]
async fn categorization_queue_leaves_hidden_accounts_out() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let hidden = c.account("Copy", AccountType::Checking).await;
    picsou::db::query("UPDATE account SET hidden = true WHERE id = $1")
        .bind(hidden.id)
        .execute(&c.app.state.db)
        .await
        .unwrap();
    let visible_row = c
        .tx(&checking, "2026-01-02", "-12", "CARREFOUR CITY", None)
        .await;
    let hidden_row = c
        .tx(&hidden, "2026-01-02", "-12", "CARREFOUR CITY", None)
        .await;
    let food = c.category("Food", "EXPENSE", None).await;

    let queue = c.get("/api/transactions/uncategorized").await;
    let ids: Vec<i64> = queue
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![visible_row]);

    let p = c
        .client
        .post("/api/categorization-rules/preview")
        .json(&json!({"matchType": "KEYWORD", "pattern": "carrefour"}))
        .send()
        .await
        .json();
    assert_eq!(p["matchCount"], 1);
    assert_eq!(p["transactions"][0]["id"], visible_row);

    let r = c
        .client
        .post("/api/categorization-rules")
        .json(&json!({"matchType": "KEYWORD", "pattern": "carrefour", "categoryId": food}))
        .send()
        .await;
    assert_eq!(r.status, 201);
    let r = c
        .client
        .post("/api/categorization-rules/recategorize")
        .send()
        .await
        .json();
    assert_eq!(r, json!({"categorized": 1}));
    let hidden_category: Option<i64> =
        picsou::db::query_scalar("SELECT category_id FROM \"transaction\" WHERE id = $1")
            .bind(hidden_row)
            .fetch_one(&c.app.state.db)
            .await
            .unwrap();
    assert_eq!(hidden_category, None);
}

#[tokio::test]
async fn recategorize_recomputes_stale_masked_card_merchant_labels() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;

    let mut bakery = NewTransaction::new(
        checking.id,
        day("2026-01-05"),
        "  CB BOULANGERIE X   FACT 300926\n123456******7",
        d("-6.50"),
    );
    bakery.merchant_label = Some("7".to_owned());
    let bakery_id = transactions::insert(&c.app.state.db, &bakery, epoch())
        .await
        .unwrap()
        .id;

    let mut market = NewTransaction::new(
        checking.id,
        day("2026-01-06"),
        "  CB CARREFOUR MARKET   FACT 300926\n123456******7",
        d("-42.00"),
    );
    market.merchant_label = Some("7".to_owned());
    let market_id = transactions::insert(&c.app.state.db, &market, epoch())
        .await
        .unwrap()
        .id;

    let r = c
        .client
        .post("/api/categorization-rules/recategorize")
        .send()
        .await;
    assert_eq!(r.status, 200);

    for (id, label, has_brand) in [
        (bakery_id, "Boulangerie X Fact", false),
        (market_id, "Carrefour Market Fact", true),
    ] {
        let (stored_label, brand): (Option<String>, Option<i64>) = picsou::db::query_as(
            "SELECT merchant_label, merchant_brand_id FROM \"transaction\" WHERE id = $1",
        )
        .bind(id)
        .fetch_one(&c.app.state.db)
        .await
        .unwrap();
        assert_eq!(stored_label.as_deref(), Some(label));
        assert_eq!(brand.is_some(), has_brand, "{label}");
    }
}

#[tokio::test]
async fn recurring_series_lifecycle_calendar_and_activity() {
    let c = ctx().await;
    let r = c.client.post("/api/recurring").json(&json!({"label": " Gym ", "expectedAmount": -29.999, "cadence": "MONTHLY", "nextDueDate": "2026-01-20"})).send().await;
    assert_eq!(r.status, 201);
    let s = r.json();
    assert_eq!(
        (
            s["label"].clone(),
            s["status"].clone(),
            s["runtimeStatus"].clone()
        ),
        (json!("Gym"), json!("CONFIRMED"), json!("SCHEDULED"))
    );
    assert_eq!(num(&s["expectedAmount"]), "-29.999");
    let id = s["id"].as_i64().unwrap();
    let list = c.get("/api/recurring").await;
    assert_eq!(num(&list[0]["expectedAmount"]), "-30.00");
    assert_eq!(list[0]["runtimeStatus"], "DUE_SOON");

    let cal = c.get("/api/recurring/calendar?horizonDays=60").await;
    let dues: Vec<_> = cal
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["dueDate"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(dues, vec!["2026-01-20", "2026-02-20"]);

    let card = c.account("Amex", AccountType::CreditCard).await;
    picsou::db::query("UPDATE account SET payment_due_date = '2026-01-25', payment_due_amount = 120.5 WHERE id = $1").bind(card.id).execute(&c.app.state.db).await.unwrap();
    let cal = c.get("/api/recurring/calendar").await;
    assert_eq!(cal[1]["seriesId"], -card.id);
    assert_eq!(cal[1]["creditCardPayment"], true);
    assert_eq!(num(&cal[1]["expectedAmount"]), "-120.50000000");

    let r = c
        .client
        .post(&format!("/api/recurring/{id}/ignore"))
        .send()
        .await;
    assert_eq!(r.json()["status"], "IGNORED");
    assert_eq!(c.get("/api/recurring?status=CONFIRMED").await, json!([]));
    assert_eq!(
        c.client
            .get("/api/recurring?status=NOPE")
            .send()
            .await
            .status,
        400
    );
    assert_eq!(
        c.client
            .delete(&format!("/api/recurring/{id}"))
            .send()
            .await
            .status,
        204
    );
    let r = c
        .client
        .post(&format!("/api/recurring/{id}/confirm"))
        .send()
        .await;
    assert_eq!(r.json()["detail"], "Recurring series not found");
    let r = c
        .client
        .post("/api/recurring")
        .json(&json!({"label": ""}))
        .send()
        .await;
    assert_eq!(
        r.json()["errors"],
        json!({"label": "must not be blank", "expectedAmount": "must not be null", "cadence": "must not be null"})
    );
}

#[tokio::test]
async fn detection_auto_confirms_a_fixed_monthly_series_and_never_resurrects_an_ignored_one() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    for date in ["2025-10-05", "2025-11-05", "2025-12-05", "2026-01-05"] {
        c.tx(&checking, date, "-15.99", "SPOTIFY", None).await;
    }
    for (date, amount) in [
        ("2025-10-10", "-80"),
        ("2025-11-10", "-100"),
        ("2025-12-10", "-110"),
        ("2026-01-10", "-95"),
    ] {
        c.tx(&checking, date, amount, "EDF", None).await;
    }
    c.tx(&checking, "2026-01-02", "-3", "Once", None).await;
    let r = c.client.post("/api/recurring/detect").send().await.json();
    assert_eq!(r, json!({"detected": 2}));
    let list = c.get("/api/recurring").await;
    let spotify = list
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["label"] == "SPOTIFY")
        .unwrap();
    assert_eq!(
        (
            spotify["status"].clone(),
            spotify["autoConfirmed"].clone(),
            spotify["cadence"].clone()
        ),
        (json!("CONFIRMED"), json!(true), json!("MONTHLY"))
    );
    assert_eq!(spotify["nextDueDate"], "2026-02-05");
    assert_eq!(num(&spotify["confidence"]), "0.904");
    let edf = list
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["label"] == "EDF")
        .unwrap();
    assert_eq!(
        (edf["status"].clone(), edf["variable"].clone()),
        (json!("SUGGESTED"), json!(true))
    );

    let feed = c.get("/api/recurring/activity").await;
    assert_eq!(feed[0]["type"], "AUTO_CONFIRMED");
    let id = spotify["id"].as_i64().unwrap();
    let undone = c
        .client
        .post(&format!("/api/recurring/{id}/undo"))
        .send()
        .await
        .json();
    assert_eq!(
        (undone["status"].clone(), undone["autoConfirmed"].clone()),
        (json!("IGNORED"), json!(false))
    );
    let r = c.client.post("/api/recurring/detect").send().await.json();
    assert_eq!(r, json!({"detected": 1}));
    let linked: i64 = picsou::db::query_scalar(
        "SELECT COUNT(*) FROM \"transaction\" WHERE recurring_series_id = $1",
    )
    .bind(id)
    .fetch_one(&c.app.state.db)
    .await
    .unwrap();
    assert_eq!(linked, 4);
}

#[tokio::test]
async fn detection_keeps_the_subscriptions_of_one_merchant_apart() {
    let mut c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    for month in ["2025-10", "2025-11", "2025-12"] {
        for (day, amount) in [("03", "-2.99"), ("11", "-11.99")] {
            let date = format!("{month}-{day}");
            c.tx(&checking, &date, amount, "APPLE.COM/BILL", None).await;
        }
    }
    let r = c.client.post("/api/recurring/detect").send().await.json();
    assert_eq!(r, json!({"detected": 2}));
    let series = |list: Value| {
        let mut rows: Vec<(String, String, i64)> = list
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                (
                    s["label"].as_str().unwrap().to_owned(),
                    num(&s["expectedAmount"]),
                    s["id"].as_i64().unwrap(),
                )
            })
            .collect();
        rows.sort();
        rows
    };
    let first = series(c.get("/api/recurring?status=CONFIRMED").await);
    assert_eq!(first.len(), 2, "{first:?}");
    assert_eq!(
        (first[0].0.as_str(), first[0].1.as_str()),
        ("APPLE.COM/BILL", "-2.99")
    );
    assert_eq!(
        (first[1].0.as_str(), first[1].1.as_str()),
        ("APPLE.COM/BILL · 11.99 €", "-11.99")
    );

    // A second run continues both, and the next charges join the series of their price.
    c.tx(&checking, "2026-01-03", "-2.99", "APPLE.COM/BILL", None)
        .await;
    c.tx(&checking, "2026-01-11", "-11.99", "APPLE.COM/BILL", None)
        .await;
    c.client.post("/api/recurring/detect").send().await;
    assert_eq!(series(c.get("/api/recurring").await), first);

    // Ignoring one leaves the other running, run after run.
    let capcut = first[1].2;
    c.client
        .post(&format!("/api/recurring/{capcut}/ignore"))
        .send()
        .await;
    let r = c.client.post("/api/recurring/detect").send().await.json();
    assert_eq!(r, json!({"detected": 1}));
    let left = series(c.get("/api/recurring?status=CONFIRMED").await);
    assert_eq!(left, first[..1]);

    c.app.create_member("bob", "password-1234").await;
    c.client = c.app.login("bob", "password-1234").await;
    assert_eq!(c.get("/api/recurring").await, json!([]));
}

#[tokio::test]
async fn detection_falls_back_to_description_without_merchant_label_or_counterparty() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;

    for (date, description) in [
        ("2025-09-05", "PRLV SEPA NAVIGO 05/09/2025 1001"),
        ("2025-10-05", "PRLV SEPA NAVIGO 05/10/2025 1002"),
        ("2025-11-05", "PRLV SEPA NAVIGO 05/11/2025 1003"),
        ("2025-12-05", "PRLV SEPA NAVIGO 05/12/2025 1004"),
    ] {
        let row = NewTransaction::new(checking.id, day(date), description, d("-86.40"));
        transactions::insert(&c.app.state.db, &row, epoch())
            .await
            .unwrap();
    }

    for (date, description) in [
        ("2025-10-12", "CB 12/10/2025 123456******7"),
        ("2025-11-12", "CB 12/11/2025 123456******7"),
        ("2025-12-12", "CB 12/12/2025 123456******7"),
    ] {
        let row = NewTransaction::new(checking.id, day(date), description, d("-12.00"));
        transactions::insert(&c.app.state.db, &row, epoch())
            .await
            .unwrap();
    }

    let r = c.client.post("/api/recurring/detect").send().await.json();
    assert_eq!(r, json!({"detected": 1}));

    let list = c.get("/api/recurring").await;
    let rows = list.as_array().unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let navigo = &rows[0];
    assert_eq!(navigo["label"], "Navigo");
    assert!(navigo.get("counterparty").is_none());
    assert_eq!(
        (
            navigo["status"].clone(),
            navigo["autoConfirmed"].clone(),
            navigo["cadence"].clone()
        ),
        (json!("CONFIRMED"), json!(true), json!("MONTHLY"))
    );
    assert_eq!(navigo["lastSeenDate"], "2025-12-05");
    assert_eq!(navigo["nextDueDate"], "2026-01-05");
    let id = navigo["id"].as_i64().unwrap();

    let linked: i64 = picsou::db::query_scalar(
        "SELECT COUNT(*) FROM \"transaction\" WHERE recurring_series_id = $1",
    )
    .bind(id)
    .fetch_one(&c.app.state.db)
    .await
    .unwrap();
    assert_eq!(linked, 4);

    let mut enriched = NewTransaction::new(
        checking.id,
        day("2026-01-05"),
        "NAVIGO PASS JANVIER",
        d("-86.40"),
    );
    enriched.merchant_label = Some("Navigo".to_owned());
    transactions::insert(&c.app.state.db, &enriched, epoch())
        .await
        .unwrap();

    let r = c.client.post("/api/recurring/detect").send().await.json();
    assert_eq!(r, json!({"detected": 1}));
    let list = c.get("/api/recurring").await;
    let rows = list.as_array().unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["id"], id);
    assert_eq!(rows[0]["lastSeenDate"], "2026-01-05");
    assert_eq!(rows[0]["nextDueDate"], "2026-02-05");
    let linked: i64 = picsou::db::query_scalar(
        "SELECT COUNT(*) FROM \"transaction\" WHERE recurring_series_id = $1",
    )
    .bind(id)
    .fetch_one(&c.app.state.db)
    .await
    .unwrap();
    assert_eq!(linked, 5);

    let undone = c
        .client
        .post(&format!("/api/recurring/{id}/undo"))
        .send()
        .await
        .json();
    assert_eq!(
        (undone["status"].clone(), undone["autoConfirmed"].clone()),
        (json!("IGNORED"), json!(false))
    );
    let r = c.client.post("/api/recurring/detect").send().await.json();
    assert_eq!(r, json!({"detected": 0}));

    c.app.create_member("bob", "password-1234").await;
    let bob = c.app.login("bob", "password-1234").await;
    assert_eq!(bob.get("/api/recurring").send().await.json(), json!([]));
}

#[tokio::test]
async fn recurring_label_matching_is_unicode_case_insensitive() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;

    // Create a confirmed series with an uppercase accented initial.
    let created = c
        .client
        .post("/api/recurring")
        .json(&json!({"label": "Élodie", "expectedAmount": -25.00, "cadence": "MONTHLY", "nextDueDate": "2026-02-05"}))
        .send()
        .await;
    assert_eq!(created.status, 201, "{}", created.text());
    let series_id = created.json()["id"].as_i64().unwrap();

    // Direct lookup with lowercase accented equivalent must find the exact same row on both PG and SQLite.
    let known = picsou::budget::recurring::series_of_member(&c.app.state.db, c.member, None)
        .await
        .unwrap();
    let key = picsou::budget::recurring::label_key("élodie");
    let found = known
        .iter()
        .find(|s| picsou::budget::recurring::label_key(&s.label) == key);
    assert_eq!(found.map(|s| s.id), Some(series_id));

    // Detection on transactions with lowercase accented label updates the existing series instead of duplicating it.
    for date in ["2025-10-05", "2025-11-05", "2025-12-05", "2026-01-05"] {
        c.tx(&checking, date, "-25.00", "élodie", None).await;
    }
    let detected = c.client.post("/api/recurring/detect").send().await.json();
    assert_eq!(detected, json!({"detected": 1}));

    let list = c.get("/api/recurring").await;
    let rows = list.as_array().unwrap();
    assert_eq!(
        rows.len(),
        1,
        "expected existing accented series to be reused, got: {rows:?}"
    );
    assert_eq!(rows[0]["id"], series_id);
}

#[tokio::test]
async fn ai_job_needs_no_member_switch_and_abstains_until_a_provider_is_plugged() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let tx = c
        .tx(&checking, "2026-01-02", "-12", "Mystery shop", None)
        .await;
    let idle = c.get("/api/transactions/categorize-ai/status").await;
    assert_eq!(
        idle,
        json!({"running": false, "total": 0, "processed": 0, "applied": 0, "suggested": 0, "done": false})
    );
    let r = c
        .client
        .post("/api/transactions/categorize-ai")
        .send()
        .await;
    // No switch to turn on: the request is the opt-in. Without a provider every call abstains.
    assert_eq!(r.status, 202);
    assert_eq!(r.json()["total"], 1);
    let mut first = Value::Null;
    for _ in 0..100 {
        first = c.get("/api/transactions/categorize-ai/status").await;
        if first["done"] == true {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(
        (
            first["done"].clone(),
            first["applied"].clone(),
            first["suggested"].clone()
        ),
        (json!(true), json!(0), json!(0))
    );
    assert_eq!(c.get("/api/budget/settings").await["aiAvailable"], false);

    struct Fixed;
    #[async_trait::async_trait]
    impl AiCategorizer for Fixed {
        async fn max_concurrency(&self) -> usize {
            2
        }
        async fn provider(&self) -> (String, Option<String>) {
            ("test".into(), Some("m".into()))
        }
        async fn categorize(
            &self,
            _: &CategorizationInput,
            _: &[CategoryOption],
            _: &[Example],
        ) -> CategorizationResult {
            CategorizationResult {
                suggestion: Some(CategorySuggestion {
                    category_slug: "courses".into(),
                    confidence: d("0.5"),
                }),
                ..CategorizationResult::empty("OK")
            }
        }
    }
    c.app.state.budget.ai.set(Arc::new(Fixed));
    assert_eq!(c.get("/api/budget/settings").await["aiAvailable"], true);
    c.client.put("/api/budget/settings").json(&json!({"cycleStartDay": 1, "aiMode": "AUTO_HIGH_CONFIDENCE", "aiConfidenceThreshold": 80})).send().await;
    let r = c
        .client
        .post("/api/transactions/categorize-ai")
        .send()
        .await
        .json();
    assert_eq!(
        (r["running"].clone(), r["total"].clone()),
        (json!(true), json!(1))
    );
    let mut status = Value::Null;
    for _ in 0..100 {
        status = c.get("/api/transactions/categorize-ai/status").await;
        if status["done"] == true {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(
        (
            status["processed"].clone(),
            status["suggested"].clone(),
            status["applied"].clone()
        ),
        (json!(1), json!(1), json!(0))
    );
    let confidence: Option<i32> =
        picsou::db::query_scalar("SELECT ai_confidence FROM \"transaction\" WHERE id = $1")
            .bind(tx)
            .fetch_one(&c.app.state.db)
            .await
            .unwrap();
    assert_eq!(confidence, Some(50));
    let logs: i64 =
        picsou::db::query_scalar("SELECT COUNT(*) FROM ai_call_log WHERE provider = 'test'")
            .fetch_one(&c.app.state.db)
            .await
            .unwrap();
    assert_eq!(logs, 1);
}

#[tokio::test]
async fn logo_proxy_is_opt_in_cached_and_falls_back_to_404() {
    let c = ctx().await;
    let brand: (i64, String) = picsou::db::query_as("SELECT id, logo_domain FROM merchant_brand WHERE logo_domain IS NOT NULL ORDER BY id LIMIT 1")
        .fetch_one(&c.app.state.db).await.unwrap();
    let r = c
        .client
        .get(&format!("/api/merchants/{}/logo", brand.0))
        .send()
        .await;
    assert_eq!((r.status.as_u16(), r.body.len()), (404, 0));

    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::path(format!("/ip3/{}.ico", brand.1)))
        .respond_with(
            wiremock::ResponseTemplate::new(200).set_body_raw(vec![1u8, 2, 3], "image/x-icon"),
        )
        .expect(1)
        .mount(&server)
        .await;
    c.app
        .state
        .budget
        .logos
        .set(Arc::new(DuckDuckGo::new(&server.uri())));
    c.client
        .put("/api/budget/settings")
        .json(&json!({"cycleStartDay": 1, "logoFetchEnabled": true, "aiMode": "SUGGEST"}))
        .send()
        .await;
    for _ in 0..2 {
        let r = c
            .client
            .get(&format!("/api/merchants/{}/logo", brand.0))
            .send()
            .await;
        assert_eq!(r.status, 200);
        assert_eq!(r.header("content-type"), Some("image/x-icon"));
        assert_eq!(r.header("cache-control"), Some("max-age=86400, private"));
        assert_eq!(r.body, vec![1u8, 2, 3]);
    }
    assert_eq!(
        c.client
            .get("/api/merchants/999999/logo")
            .send()
            .await
            .status,
        404
    );
}

#[tokio::test]
async fn refs_handles_soft_deleted_account_without_panicking() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    c.tx(&checking, "2026-01-05", "-15", "Coffee", None).await;
    let rows = picsou::budget::repo::member_between(
        &c.app.state.db,
        c.member,
        day("2026-01-01"),
        day("2026-01-31"),
    )
    .await
    .unwrap();
    assert_eq!(rows.len(), 1);
    picsou::db::query("UPDATE account SET deleted_at = $2 WHERE id = $1")
        .bind(checking.id)
        .bind(c.app.state.clock.now())
        .execute(&c.app.state.db)
        .await
        .unwrap();
    let refs = picsou::budget::repo::Refs::load(&c.app.state.db, &rows)
        .await
        .unwrap();
    assert!(refs.account(&rows[0]).is_none());
    assert!(refs.response(&rows[0]).is_none());
}

#[tokio::test]
async fn logo_fetch_aborts_streaming_body_past_size_cap() {
    use picsou::budget::logos::LogoSource;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req = [0u8; 2048];
        let _ = socket.read(&mut req).await;
        let _ = socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: image/png\r\n\r\n",
            )
            .await;
        let payload = vec![0xABu8; 64 * 1024];
        let header = format!("{:x}\r\n", payload.len());
        // Send 1152 KiB (> 1 MiB cap) and hold the stream open without a terminating 0 chunk.
        for _ in 0..18 {
            if socket.write_all(header.as_bytes()).await.is_err()
                || socket.write_all(&payload).await.is_err()
                || socket.write_all(b"\r\n").await.is_err()
            {
                return;
            }
        }
        let _ = socket.flush().await;
        tokio::time::sleep(Duration::from_secs(30)).await;
    });

    let ddg = DuckDuckGo::new(&format!("http://{addr}"));
    let result = tokio::time::timeout(Duration::from_secs(2), ddg.fetch("example.com"))
        .await
        .expect("logo fetch must abort once the 1 MiB cap is exceeded instead of waiting for EOF");
    assert!(result.is_none());
    server.abort();
}

#[tokio::test]
async fn ai_job_does_not_copy_failed_leader_error_to_same_chunk_duplicates() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let tx1 = c
        .tx(&checking, "2026-01-02", "-8.50", "Boulangerie Martin", None)
        .await;
    let tx2 = c
        .tx(
            &checking,
            "2026-01-03",
            "-11.00",
            "Boulangerie Martin",
            None,
        )
        .await;

    struct FailFirst {
        calls: AtomicUsize,
    }
    #[async_trait::async_trait]
    impl AiCategorizer for FailFirst {
        async fn max_concurrency(&self) -> usize {
            4
        }
        async fn provider(&self) -> (String, Option<String>) {
            ("flaky".into(), Some("m".into()))
        }
        async fn categorize(
            &self,
            _: &CategorizationInput,
            _: &[CategoryOption],
            _: &[Example],
        ) -> CategorizationResult {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                CategorizationResult {
                    error: Some("temporary provider error".into()),
                    ..CategorizationResult::empty("ERROR")
                }
            } else {
                CategorizationResult {
                    suggestion: Some(CategorySuggestion {
                        category_slug: "courses".into(),
                        confidence: d("0.95"),
                    }),
                    ..CategorizationResult::empty("OK")
                }
            }
        }
    }

    c.app.state.budget.ai.set(Arc::new(FailFirst {
        calls: AtomicUsize::new(0),
    }));
    c.client
        .put("/api/budget/settings")
        .json(&json!({
            "cycleStartDay": 1,
            "aiCategorizationEnabled": true,
            "aiMode": "AUTO_HIGH_CONFIDENCE",
            "aiConfidenceThreshold": 80
        }))
        .send()
        .await;

    let started = c
        .client
        .post("/api/transactions/categorize-ai")
        .send()
        .await
        .json();
    assert_eq!(started["total"], 2);

    let mut status = Value::Null;
    for _ in 0..100 {
        status = c.get("/api/transactions/categorize-ai/status").await;
        if status["done"] == true {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(status["processed"], 2);
    assert_eq!(
        status["applied"], 1,
        "same-chunk duplicate must not inherit the leader's ERROR: {status}"
    );

    let logs: Vec<(i64, String, Option<String>, bool)> = picsou::db::query_as(
        "SELECT transaction_id, status, error, applied FROM ai_call_log \
         WHERE provider = 'flaky' ORDER BY id",
    )
    .fetch_all(&c.app.state.db)
    .await
    .unwrap();
    assert_eq!(logs.len(), 2, "{logs:?}");
    assert_eq!(logs[0].0, tx2);
    assert_eq!(logs[0].1, "ERROR");
    assert_eq!(logs[1].0, tx1);
    assert_eq!(logs[1].1, "OK");
    assert!(logs[1].2.is_none());
    assert!(logs[1].3);
}

#[tokio::test]
async fn envelopes_list_batches_multiple_rollups_leaves_and_empty_budgets() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let food = c.category("Food", "EXPENSE", None).await;
    let snacks = c.category("Snacks", "EXPENSE", Some(food)).await;
    let transport = c.category("Transport", "EXPENSE", None).await;
    let unused = c.category("Unused", "EXPENSE", None).await;

    for (cat, limit) in [(food, 400.0), (transport, 100.0), (unused, 50.0)] {
        let r = c
            .client
            .post("/api/budgets")
            .json(&json!({"categoryId": cat, "monthlyLimit": limit}))
            .send()
            .await;
        assert_eq!(r.status, 201);
    }

    c.tx(&checking, "2026-01-05", "-120.50", "Market", Some(food))
        .await;
    c.tx(&checking, "2026-01-06", "-30.00", "Chips", Some(snacks))
        .await;
    c.tx(&checking, "2026-01-07", "-25.00", "Metro", Some(transport))
        .await;

    let list = c.get("/api/budgets").await;
    let arr = list.as_array().unwrap();
    assert_eq!(arr.len(), 3);
    assert_eq!(
        (
            arr[0]["categoryId"].as_i64(),
            arr[0]["rollup"].as_bool(),
            num(&arr[0]["spent"])
        ),
        (Some(food), Some(true), "150.50000000".into())
    );
    assert_eq!(
        (
            arr[1]["categoryId"].as_i64(),
            arr[1]["rollup"].as_bool(),
            num(&arr[1]["spent"])
        ),
        (Some(transport), Some(false), "25.00000000".into())
    );
    assert_eq!(
        (
            arr[2]["categoryId"].as_i64(),
            arr[2]["rollup"].as_bool(),
            num(&arr[2]["spent"])
        ),
        (Some(unused), Some(false), "0".into())
    );
}

#[tokio::test]
async fn envelopes_and_cashflow_convert_foreign_currency_transactions_to_euros() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let yahoo = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v8/finance/chart/USDEUR=X"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "chart": {"result": [{
                "meta": {"currency": "EUR", "regularMarketPrice": 0.9},
                "timestamp": [1768471200],
                "indicators": {"quote": [{"close": [0.9]}]}
            }], "error": null}
        })))
        .mount(&yahoo)
        .await;
    let app = TestApp::builder()
        .with_admin()
        .env("YAHOO_FINANCE_BASE_URL", yahoo.uri())
        .spawn()
        .await;
    let (_, member) = app.create_member("alice", "password-1234").await;
    let client = app.login("alice", "password-1234").await;
    let c = Ctx {
        app,
        member,
        client,
    };

    let checking = c.account("Courant", AccountType::Checking).await;
    let food = c.category("Food", "EXPENSE", None).await;
    let r = c
        .client
        .post("/api/budgets")
        .json(&json!({"categoryId": food, "monthlyLimit": 400.0}))
        .send()
        .await;
    assert_eq!(r.status, 201, "{}", r.text());

    c.tx(&checking, "2026-01-05", "-100", "Shop", Some(food))
        .await;
    let mut usd = NewTransaction::new(checking.id, day("2026-01-06"), "Diner", d("-100"));
    usd.counterparty = Some("Diner".to_owned());
    usd.category_id = Some(food);
    usd.native_currency = "USD".to_owned();
    transactions::insert(&c.app.state.db, &usd, epoch())
        .await
        .unwrap();

    // 100 EUR + 100 USD at 0.90 = 190 EUR, not 200.
    let b = &c.get("/api/budgets").await[0];
    assert_eq!(d(&num(&b["spent"])), d("190"));

    // Two USD 0.04 charges each round to EUR 0.04. A combined conversion would lose a cent.
    usd.amount = d("-0.04");
    for _ in 0..2 {
        transactions::insert(&c.app.state.db, &usd, epoch())
            .await
            .unwrap();
    }
    for path in ["/api/cashflow", "/api/cashflow/flow"] {
        assert_eq!(
            d(&num(&c.get(path).await["expense"])),
            d("190.08"),
            "{path}"
        );
    }
    let spending = c.get("/api/spending/by-category").await;
    assert_eq!(d(&num(&spending["totalExpense"])), d("190.08"));
}

#[tokio::test]
async fn concurrent_first_reads_seed_the_default_categories_once() {
    let app = TestApp::with_admin().await;
    let (_, member) = app.create_member("alice", "password-1234").await;
    let db = &app.state.db;
    let (a, b) = tokio::join!(
        picsou::ledger::categorize::ensure_seeded(db, member, epoch()),
        picsou::ledger::categorize::ensure_seeded(db, member, epoch()),
    );
    a.unwrap();
    b.unwrap();
    let (rows, slugs): (i64, i64) = picsou::db::query_as(
        "SELECT COUNT(*), COUNT(DISTINCT slug) FROM category WHERE member_id = $1",
    )
    .bind(member)
    .fetch_one(db)
    .await
    .unwrap();
    assert!(rows > 0);
    assert_eq!(rows, slugs, "each default category exists once");
    // A seeded member is answered without opening a write transaction.
    picsou::ledger::categorize::ensure_seeded(db, member, epoch())
        .await
        .unwrap();
}

#[tokio::test]
async fn forward_fill_reads_only_the_asked_accounts() {
    let c = ctx().await;
    let a = c.account("A", AccountType::Checking).await;
    let b = c.account("B", AccountType::Checking).await;
    for (id, bal) in [(a.id, "10"), (b.id, "20")] {
        picsou::db::query(
            "INSERT INTO balance_snapshot (account_id, date, balance, invested_amount, created_at, source) \
             VALUES ($1, $2, $3, $3, now(), 'DERIVED')",
        )
        .bind(id)
        .bind(day("2026-01-02"))
        .bind(d(bal))
        .execute(&c.app.state.db)
        .await
        .unwrap();
    }
    let from = day("2026-01-01");
    let only_a = picsou::ledger::snapshots::forward_fill_data(&c.app.state.db, from, Some(&[a.id]))
        .await
        .unwrap();
    assert_eq!(only_a.len(), 1);
    assert_eq!(only_a[0].account_id, a.id);
    let none = picsou::ledger::snapshots::forward_fill_data(&c.app.state.db, from, Some(&[]))
        .await
        .unwrap();
    assert!(none.is_empty());
    let all = picsou::ledger::snapshots::forward_fill_data(&c.app.state.db, from, None)
        .await
        .unwrap();
    assert_eq!(all.len(), 2);
}

#[tokio::test]
async fn trade_republic_trades_flow_as_investments_and_stay_out_of_spending() {
    let c = ctx().await;
    let upload_csv = |path: String, csv: String| {
        let client = c.client.clone();
        async move {
            let body = format!(
                "--XyZ\r\nContent-Disposition: form-data; name=\"file\"; filename=\"export.csv\"\r\nContent-Type: text/csv\r\n\r\n{csv}\r\n--XyZ--\r\n"
            );
            let r = client
                .post(&path)
                .body("multipart/form-data; boundary=XyZ", body)
                .send()
                .await;
            assert_eq!(r.status, 200, "{path}: {}", r.text());
            r.json()
        }
    };

    let accounts = upload_csv(
        "/api/tr/import".to_owned(),
        "TR Cash,CHECKING,1000\nTR PEA,PEA,500\nTR Titres,COMPTE_TITRES,500".to_owned(),
    )
    .await;
    let tr_cash = accounts[0]["id"].as_i64().unwrap();
    let tr_pea = accounts[1]["id"].as_i64().unwrap();
    let tr_cto = accounts[2]["id"].as_i64().unwrap();

    let header = "datetime,date,account_type,category,type,asset_class,name,symbol,shares,price,amount,fee,tax,currency,original_amount,original_currency,fx_rate,description,transaction_id";
    let csv = [
        header,
        "2026-01-02T10:00:00Z,2026-01-02,DEFAULT,CASH,DEPOSIT,,,,,,2000.00,0,0,EUR,,,,Salary,tr-sal",
        "2026-01-03T10:00:00Z,2026-01-03,DEFAULT,CASH,CARD_PAYMENT,,,,,,-200.00,0,0,EUR,,,,Groceries,tr-card",
        "2026-01-05T10:00:00Z,2026-01-05,PEA,TRADING,BUY,ETF,World ETF,CW8,3,100,-300.00,0,0,EUR,,,,,tr-buy",
        "2026-01-06T10:00:00Z,2026-01-06,DEFAULT,TRADING,SELL,STOCK,Acme Corp,ACM,1,100,100.00,0,0,EUR,,,,,tr-sell",
    ]
    .join("\n");
    let imported = upload_csv(
        format!("/api/tr/accounts/{tr_cash}/transactions/import-csv"),
        csv,
    )
    .await;
    assert_eq!(
        imported,
        json!({ "inserted": 6, "skipped": 0, "nonEur": 0 })
    );

    // Cashflow excludes both the BUY cash leg and the SELL cash leg.
    let cf = c.get("/api/cashflow").await;
    assert_eq!(d(&num(&cf["income"])), d("2000"));
    assert_eq!(d(&num(&cf["expense"])), d("200"));
    assert_eq!(d(&num(&cf["net"])), d("1800"));

    // Spending breakdown counts only real expenses, never securities purchases.
    let spending = c.get("/api/spending/by-category").await;
    assert_eq!(d(&num(&spending["totalExpense"])), d("200"));
    assert_eq!(spending["categories"].as_array().unwrap().len(), 1);

    // Sankey flow maps BUY -> SAVINGS on TR PEA, SELL -> WITHDRAWAL on TR Titres, and cancels transfers.
    let flow = c.get("/api/cashflow/flow").await;
    assert_eq!(d(&num(&flow["income"])), d("2000"));
    assert_eq!(d(&num(&flow["expense"])), d("200"));
    assert_eq!(d(&num(&flow["net"])), d("1800"));
    assert_eq!(d(&num(&flow["saved"])), d("300"));
    assert_eq!(d(&num(&flow["withdrawn"])), d("100"));
    assert_eq!(d(&num(&flow["transferredOut"])), d("0"));
    assert_eq!(d(&num(&flow["transferredIn"])), d("0"));

    let nodes = flow["nodes"].as_array().unwrap();
    let pea_node = nodes
        .iter()
        .find(|n| n["key"] == format!("acct:{tr_pea}"))
        .expect("TR PEA savings node");
    assert_eq!(pea_node["type"], "SAVINGS");
    assert_eq!(pea_node["assetClass"], "INVESTMENT");
    let cto_node = nodes
        .iter()
        .find(|n| n["key"] == format!("acct:{tr_cto}"))
        .expect("TR Titres withdrawal node");
    assert_eq!(cto_node["type"], "WITHDRAWAL");
    assert_eq!(cto_node["assetClass"], "INVESTMENT");
    assert!(
        !nodes
            .iter()
            .any(|n| n["type"] == "TRANSFER_OUT" || n["type"] == "TRANSFER_IN"),
        "paired TR trade legs must cancel out in external transfers: {nodes:?}"
    );
    let unspent_link = flow["links"].as_array().unwrap().last().unwrap();
    assert_eq!(d(&num(&unspent_link["value"])), d("1600"));

    // Allocation still records the positive investment contribution on TR PEA.
    let alloc = c.get("/api/allocation").await;
    assert_eq!(d(&num(&alloc["totalContributions"])), d("300"));
    let contribs = alloc["contributions"].as_array().unwrap();
    assert_eq!(contribs.len(), 1);
    assert_eq!(contribs[0]["accountId"], tr_pea);
    assert_eq!(contribs[0]["assetClass"], "INVESTMENT");
    assert_eq!(d(&num(&contribs[0]["amount"])), d("300"));

    // Safety net: if a member manually reclassifies a `_cash` leg as EXPENSE, its mirrored `_inv`
    // leg is consumed so the Sankey neither double-counts it as SAVINGS nor invents TRANSFER_OUT.
    let manual_csv = [
        header,
        "2026-01-10T10:00:00Z,2026-01-10,PEA,TRADING,BUY,ETF,World ETF,CW8,1,150,-150.00,0,0,EUR,,,,,tr-manual",
    ]
    .join("\n");
    let imported_manual = upload_csv(
        format!("/api/tr/accounts/{tr_cash}/transactions/import-csv"),
        manual_csv,
    )
    .await;
    assert_eq!(
        imported_manual,
        json!({ "inserted": 2, "skipped": 0, "nonEur": 0 })
    );
    let custom_expense = c.category("Custom Expense", "EXPENSE", None).await;
    let manual_cash_id: i64 = picsou::db::query_scalar(
        "SELECT id FROM \"transaction\" WHERE external_id = 'tr-manual_cash'",
    )
    .fetch_one(&c.app.state.db)
    .await
    .unwrap();
    let reclass = c
        .client
        .put(&format!("/api/transactions/{manual_cash_id}/category"))
        .json(&json!({ "categoryId": custom_expense }))
        .send()
        .await;
    assert_eq!(reclass.status, 204, "{}", reclass.text());

    let flow_after = c.get("/api/cashflow/flow").await;
    assert_eq!(d(&num(&flow_after["expense"])), d("350"));
    assert_eq!(d(&num(&flow_after["saved"])), d("300"));
    assert_eq!(d(&num(&flow_after["withdrawn"])), d("100"));
    assert_eq!(d(&num(&flow_after["transferredOut"])), d("0"));
    assert_eq!(d(&num(&flow_after["transferredIn"])), d("0"));
    let unspent_after = flow_after["links"].as_array().unwrap().last().unwrap();
    assert_eq!(d(&num(&unspent_after["value"])), d("1450"));
}

#[tokio::test]
async fn joint_account_ownership_share_weights_cashflow_flow_envelopes_allocation_and_recurring() {
    let c = ctx().await;
    let (_, bob_id) = c.app.create_member("bob", "password-1234").await;
    let bob = c.app.login("bob", "password-1234").await;

    let personal = c.account("Personal", AccountType::Checking).await;
    let mut joint_draft = NewAccount::new(c.member, "Joint", AccountType::Checking);
    joint_draft.current_balance = d("2000");
    let joint = accounts::insert(&c.app.state.db, &joint_draft, epoch())
        .await
        .unwrap();

    // 50/50 split on the joint checking account; personal has no ownership rows (defaults to 100%).
    for member_id in [c.member, bob_id] {
        picsou::db::query(
            "INSERT INTO account_ownership (account_id, member_id, share_percent, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $4)",
        )
        .bind(joint.id)
        .bind(member_id)
        .bind(d("50"))
        .bind(epoch())
        .execute(&c.app.state.db)
        .await
        .unwrap();
    }

    let groceries = c.category("Groceries", "EXPENSE", None).await;
    let salary = c.category("Salary", "INCOME", None).await;
    let rent = c.category("Rent", "EXPENSE", None).await;

    // Envelope on groceries so we verify weighted spend.
    let env_res = c
        .client
        .post("/api/budgets")
        .json(&json!({ "categoryId": groceries, "monthlyLimit": 500 }))
        .send()
        .await;
    assert_eq!(env_res.status, 201, "{}", env_res.text());

    // Current cycle is 2026-01-01..2026-01-31 (TestApp clock starts on 2026-01-15).
    c.tx(
        &personal,
        "2026-01-02",
        "2000.00",
        "ACME Payroll",
        Some(salary),
    )
    .await;
    c.tx(
        &personal,
        "2026-01-04",
        "-100.00",
        "Market",
        Some(groceries),
    )
    .await;
    c.tx(
        &joint,
        "2026-01-03",
        "400.00",
        "Shared Refund",
        Some(salary),
    )
    .await;
    c.tx(
        &joint,
        "2026-01-06",
        "-300.00",
        "Supermarket",
        Some(groceries),
    )
    .await;

    // Regular monthly series on personal (-20) and joint (-1000), across 3 months.
    for date in ["2025-11-05", "2025-12-05", "2026-01-05"] {
        c.tx(&personal, date, "-20.00", "Personal Sub", None).await;
        c.tx(&joint, date, "-1000.00", "Joint Rent", Some(rent))
            .await;
    }

    // Manual recurring series (no linked transactions -> stays 100%).
    let manual = c
        .client
        .post("/api/recurring")
        .json(&json!({
            "label": "Manual Gym",
            "expectedAmount": -50,
            "cadence": "MONTHLY",
            "nextDueDate": "2026-01-25"
        }))
        .send()
        .await;
    assert_eq!(manual.status, 201, "{}", manual.text());

    // Cashflow for Alice: income = 2000 + 50%*400 = 2200; expense = 100 + 20 + 50%*300 + 50%*1000 = 770.
    let cf = c.get("/api/cashflow").await;
    assert_eq!(d(&num(&cf["income"])), d("2200"));
    assert_eq!(d(&num(&cf["expense"])), d("770"));
    assert_eq!(d(&num(&cf["net"])), d("1430"));

    // Sankey flow matches weighted cashflow.
    let flow = c.get("/api/cashflow/flow").await;
    assert_eq!(d(&num(&flow["income"])), d("2200"));
    assert_eq!(d(&num(&flow["expense"])), d("770"));
    assert_eq!(d(&num(&flow["net"])), d("1430"));

    // Spending by category + category drill-down totals are weighted (100 + 50%*300 = 250),
    // while individual transactions in the drill-down keep raw amounts (-300).
    let by_cat = c.get("/api/spending/by-category").await;
    assert_eq!(d(&num(&by_cat["totalExpense"])), d("770"));
    let groceries_spend = by_cat["categories"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["categoryId"] == groceries)
        .expect("groceries category spend");
    assert_eq!(d(&num(&groceries_spend["amount"])), d("250"));

    let detail = c.get(&format!("/api/spending/category/{groceries}")).await;
    assert_eq!(d(&num(&detail["total"])), d("-250"));
    let raw_joint_tx = detail["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["accountId"] == joint.id)
        .expect("joint transaction in drill");
    assert_eq!(d(&num(&raw_joint_tx["amount"])), d("-300"));

    // Raw transaction list keeps raw amounts untouched.
    let raw_list = c
        .get("/api/transactions?from=2026-01-01&to=2026-01-31")
        .await;
    let raw_tx = raw_list
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["accountId"] == joint.id && t["description"] == "Supermarket")
        .expect("raw supermarket transaction");
    assert_eq!(d(&num(&raw_tx["amount"])), d("-300"));

    // Budget envelope spent is weighted (250).
    let budgets = c.get("/api/budgets").await;
    let groceries_budget = budgets
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["categoryId"] == groceries)
        .expect("groceries budget");
    assert_eq!(d(&num(&groceries_budget["spent"])), d("250"));
    assert_eq!(d(&num(&groceries_budget["remaining"])), d("250"));

    // Allocation stock is weighted: 1000 (personal 100%) + 1000 (joint 50% of 2000) = 2000.
    let alloc = c.get("/api/allocation").await;
    assert_eq!(d(&num(&alloc["totalStock"])), d("2000"));

    // Recurring detection + read APIs weigh joint-account series at 50%, personal & manual at 100%.
    let detected = c.client.post("/api/recurring/detect").send().await.json();
    assert_eq!(detected["detected"], 2);

    let recurring = c.get("/api/recurring").await;
    let series = recurring.as_array().unwrap();
    let joint_series = series
        .iter()
        .find(|s| s["label"] == "Joint Rent")
        .expect("joint recurring series");
    assert_eq!(d(&num(&joint_series["expectedAmount"])), d("-500"));
    assert_eq!(d(&num(&joint_series["amountMin"])), d("-500"));
    assert_eq!(d(&num(&joint_series["amountMax"])), d("-500"));
    assert_eq!(num(&joint_series["sharePercent"]), "50");
    assert_eq!(d(&num(&joint_series["rawAmount"])), d("-1000"));

    let personal_series = series
        .iter()
        .find(|s| s["label"] == "Personal Sub")
        .expect("personal recurring series");
    assert_eq!(d(&num(&personal_series["expectedAmount"])), d("-20"));
    assert!(personal_series.get("sharePercent").is_none());
    assert!(personal_series.get("rawAmount").is_none());

    let manual_series = series
        .iter()
        .find(|s| s["label"] == "Manual Gym")
        .expect("manual recurring series");
    assert_eq!(d(&num(&manual_series["expectedAmount"])), d("-50"));
    assert!(manual_series.get("sharePercent").is_none());
    assert!(manual_series.get("rawAmount").is_none());

    let calendar = c.get("/api/recurring/calendar?horizonDays=40").await;
    let cal_joint = calendar
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["label"] == "Joint Rent")
        .expect("joint rent occurrence in calendar");
    assert_eq!(d(&num(&cal_joint["expectedAmount"])), d("-500"));
    assert_eq!(num(&cal_joint["sharePercent"]), "50");
    assert_eq!(d(&num(&cal_joint["rawAmount"])), d("-1000"));

    let cal_personal = calendar
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["label"] == "Personal Sub")
        .expect("personal sub occurrence in calendar");
    assert!(cal_personal.get("sharePercent").is_none());
    assert!(cal_personal.get("rawAmount").is_none());

    // Co-owner Bob sees only his 50% share of the joint account and nothing from Alice's personal account.
    let bob_cf = bob.get("/api/cashflow").send().await.json();
    assert_eq!(d(&num(&bob_cf["income"])), d("200"));
    assert_eq!(d(&num(&bob_cf["expense"])), d("650"));
    assert_eq!(d(&num(&bob_cf["net"])), d("-450"));

    let bob_alloc = bob.get("/api/allocation").send().await.json();
    assert_eq!(d(&num(&bob_alloc["totalStock"])), d("1000"));
}

#[tokio::test]
async fn recurring_detection_ignores_transfer_categorized_transactions() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let transfer_cat = c.category("Internal Transfer", "TRANSFER", None).await;
    let expense_cat = c.category("Subscriptions", "EXPENSE", None).await;

    for date in ["2025-10-05", "2025-11-05", "2025-12-05", "2026-01-05"] {
        c.tx(
            &checking,
            date,
            "-800.00",
            "Virement Compte Joint",
            Some(transfer_cat),
        )
        .await;
        c.tx(
            &checking,
            date,
            "-15.99",
            "Streaming Service",
            Some(expense_cat),
        )
        .await;
        c.tx(&checking, date, "-9.99", "Cloud Storage", None).await;
    }

    let detected = c.client.post("/api/recurring/detect").send().await.json();
    assert_eq!(detected["detected"], 2);

    let list = c.get("/api/recurring").await;
    let labels: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["label"].as_str().unwrap())
        .collect();
    assert!(labels.contains(&"Streaming Service"));
    assert!(labels.contains(&"Cloud Storage"));
    assert!(
        !labels.contains(&"Virement Compte Joint"),
        "TRANSFER transactions must not be detected as recurring: {labels:?}"
    );

    let linked_transfers: i64 = picsou::db::query_scalar(
        "SELECT COUNT(*) FROM \"transaction\" WHERE category_id = $1 AND recurring_series_id IS NOT NULL",
    )
    .bind(transfer_cat)
    .fetch_one(&c.app.state.db)
    .await
    .unwrap();
    assert_eq!(linked_transfers, 0);
}

#[tokio::test]
async fn recurring_series_exposes_share_percent_and_raw_amount_only_when_weighted() {
    let c = ctx().await;
    let (_, bob_id) = c.app.create_member("bob", "password-1234").await;

    let personal = c.account("Personal", AccountType::Checking).await;
    let joint = c.account("Joint", AccountType::Checking).await;
    for member_id in [c.member, bob_id] {
        picsou::db::query(
            "INSERT INTO account_ownership (account_id, member_id, share_percent, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $4)",
        )
        .bind(joint.id)
        .bind(member_id)
        .bind(d("50"))
        .bind(epoch())
        .execute(&c.app.state.db)
        .await
        .unwrap();
    }

    for date in ["2025-11-05", "2025-12-05", "2026-01-05"] {
        c.tx(&joint, date, "-1932.58", "Shared Loan Payment", None)
            .await;
        c.tx(&personal, date, "-19.99", "Full Owner Plan", None)
            .await;
    }

    let detected = c.client.post("/api/recurring/detect").send().await.json();
    assert_eq!(detected["detected"], 2);

    let list = c.get("/api/recurring").await;
    let rows = list.as_array().unwrap();
    let shared = rows
        .iter()
        .find(|s| s["label"] == "Shared Loan Payment")
        .expect("shared loan series");
    assert_eq!(num(&shared["expectedAmount"]), "-966.29");
    assert_eq!(num(&shared["sharePercent"]), "50");
    assert_eq!(num(&shared["rawAmount"]), "-1932.58");

    let owned = rows
        .iter()
        .find(|s| s["label"] == "Full Owner Plan")
        .expect("full-owner series");
    assert_eq!(num(&owned["expectedAmount"]), "-19.99");
    assert!(owned.get("sharePercent").is_none());
    assert!(owned.get("rawAmount").is_none());
}

#[tokio::test]
async fn exclude_from_net_worth_hides_account_from_wealth_but_keeps_it_in_budget() {
    let c = ctx().await;
    let (_, _bob_id) = c.app.create_member("bob", "password-1234").await;
    let bob = c.app.login("bob", "password-1234").await;

    // Share all of Alice's accounts with Bob so family dashboard visibility is exercised too.
    let share_res = c
        .client
        .put("/api/family/sharing")
        .json(&json!({
            "resourceType": "ACCOUNT",
            "sharingLevel": "ALL"
        }))
        .send()
        .await;
    assert_eq!(share_res.status, 200, "{}", share_res.text());

    // Regular checking account (1000 EUR).
    let regular_res = c
        .client
        .post("/api/accounts")
        .json(&json!({
            "name": "Regular Checking",
            "type": "CHECKING",
            "currency": "EUR",
            "currentBalance": 1000,
            "isManual": true,
            "color": "#6366f1"
        }))
        .send()
        .await;
    assert_eq!(regular_res.status, 201, "{}", regular_res.text());
    let regular = regular_res.json();
    assert!(regular.get("excludeFromNetWorth").is_none());

    // Budget-only account (500 EUR balance, excluded from net worth).
    let budget_only_res = c
        .client
        .post("/api/accounts")
        .json(&json!({
            "name": "Meal Vouchers",
            "type": "CHECKING",
            "currency": "EUR",
            "currentBalance": 500,
            "isManual": true,
            "color": "#10b981",
            "excludeFromNetWorth": true
        }))
        .send()
        .await;
    assert_eq!(budget_only_res.status, 201, "{}", budget_only_res.text());
    let budget_only = budget_only_res.json();
    assert_eq!(budget_only["excludeFromNetWorth"], true);
    let budget_only_id = budget_only["id"].as_i64().unwrap();

    // Add a categorized expense on the budget-only account and an envelope for it.
    let food = c.category("Food", "EXPENSE", None).await;
    let budget_acct =
        picsou::ledger::accounts::get_or_throw(&c.app.state.db, budget_only_id, c.member)
            .await
            .unwrap();
    c.tx(
        &budget_acct,
        "2026-01-12",
        "-120.00",
        "Supermarket",
        Some(food),
    )
    .await;
    let env_res = c
        .client
        .post("/api/budgets")
        .json(&json!({ "categoryId": food, "monthlyLimit": 300 }))
        .send()
        .await;
    assert_eq!(env_res.status, 201, "{}", env_res.text());

    // Dashboard net worth and assets only see the 1000 EUR regular checking account.
    let dash = c.get("/api/dashboard").await;
    assert_eq!(d(&num(&dash["totalNetWorth"])), d("1000"));
    assert_eq!(dash["assets"].as_array().unwrap().len(), 1);
    assert_eq!(dash["assets"][0]["name"], "Regular Checking");

    // Wealth allocation stock only sees 1000 EUR.
    let alloc = c.get("/api/allocation").await;
    assert_eq!(d(&num(&alloc["totalStock"])), d("1000"));

    // Family dashboard excludes the budget-only account from shared wealth.
    let fam = bob.get("/api/family/dashboard").send().await.json();
    assert_eq!(d(&num(&fam["totalSharedNetWorth"])), d("1000"));
    assert_eq!(fam["sharedAccounts"].as_array().unwrap().len(), 1);
    assert_eq!(fam["sharedAccounts"][0]["name"], "Regular Checking");

    // Cashflow, Sankey flow, envelopes and global transactions all include the -120 EUR expense.
    let cf = c.get("/api/cashflow").await;
    assert_eq!(d(&num(&cf["expense"])), d("120"));

    let flow = c.get("/api/cashflow/flow").await;
    assert_eq!(d(&num(&flow["expense"])), d("120"));

    let envelopes = c.get("/api/budgets").await;
    let food_env = envelopes
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["categoryId"] == food)
        .expect("food envelope");
    assert_eq!(d(&num(&food_env["spent"])), d("120"));

    let txs = c
        .get("/api/transactions?from=2026-01-01&to=2026-01-31")
        .await;
    assert!(
        txs.as_array()
            .unwrap()
            .iter()
            .any(|t| t["description"] == "Supermarket"),
        "budget-only account transactions must stay visible in /api/transactions"
    );

    // Updating the account to excludeFromNetWorth=false restores it to net worth.
    let path = format!("/api/accounts/{budget_only_id}");
    let updated_res = c
        .client
        .put(&path)
        .json(&json!({
            "name": "Meal Vouchers",
            "type": "CHECKING",
            "currency": "EUR",
            "currentBalance": 500,
            "isManual": true,
            "color": "#10b981",
            "excludeFromNetWorth": false
        }))
        .send()
        .await;
    assert_eq!(updated_res.status, 200, "{}", updated_res.text());
    let updated = updated_res.json();
    assert!(updated.get("excludeFromNetWorth").is_none());

    let dash_after = c.get("/api/dashboard").await;
    assert_eq!(d(&num(&dash_after["totalNetWorth"])), d("1500"));
}

#[tokio::test]
async fn per_transaction_personal_share_weights_budget_and_falls_back_to_account_ownership() {
    let c = ctx().await;
    let (_, bob_id) = c.app.create_member("bob", "password-1234").await;
    let bob = c.app.login("bob", "password-1234").await;

    let personal = c.account("Personal Checking", AccountType::Checking).await;
    let joint = c.account("Joint Checking", AccountType::Checking).await;
    for member_id in [c.member, bob_id] {
        picsou::db::query(
            "INSERT INTO account_ownership (account_id, member_id, share_percent, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $4)",
        )
        .bind(joint.id)
        .bind(member_id)
        .bind(d("50"))
        .bind(epoch())
        .execute(&c.app.state.db)
        .await
        .unwrap();
    }

    let groceries = c.category("Groceries", "EXPENSE", None).await;
    let env_res = c
        .client
        .post("/api/budgets")
        .json(&json!({ "categoryId": groceries, "monthlyLimit": 200 }))
        .send()
        .await;
    assert_eq!(env_res.status, 201, "{}", env_res.text());

    // 23.45 EUR grocery run on personal account where 7.50 EUR is reimbursed -> 15.95 EUR (68.0171%).
    let tx_id = c
        .tx(
            &personal,
            "2026-01-10",
            "-23.45",
            "Corner Market",
            Some(groceries),
        )
        .await;

    // Invalid percentages are rejected with 422.
    let patch_path = format!("/api/transactions/{tx_id}");
    let too_high = c
        .client
        .patch(&patch_path)
        .json(&json!({ "personalSharePercent": 101 }))
        .send()
        .await;
    assert_eq!(too_high.status, 422, "{}", too_high.text());

    let negative = c
        .client
        .patch(&patch_path)
        .json(&json!({ "personalSharePercent": -1 }))
        .send()
        .await;
    assert_eq!(negative.status, 422, "{}", negative.text());
    assert!(
        negative.text().contains("must be between 0 and 100"),
        "{}",
        negative.text()
    );

    let in_french = c
        .client
        .patch(&patch_path)
        .header("Accept-Language", "fr")
        .json(&json!({ "personalSharePercent": 101 }))
        .send()
        .await;
    assert_eq!(in_french.status, 422, "{}", in_french.text());
    assert!(
        in_french.text().contains("compris entre 0 et 100"),
        "{}",
        in_french.text()
    );

    // Another member cannot patch Alice's transaction.
    let foreign = bob
        .patch(&patch_path)
        .json(&json!({ "personalSharePercent": 50 }))
        .send()
        .await;
    assert_eq!(foreign.status, 404, "{}", foreign.text());

    // Apply 68.0171% personal share -> counts as -15.95 EUR in cashflow, flow, envelopes & drill-down.
    let patched_res = c
        .client
        .patch(&patch_path)
        .json(&json!({ "personalSharePercent": 68.0171 }))
        .send()
        .await;
    assert_eq!(patched_res.status, 200, "{}", patched_res.text());
    let patched = patched_res.json();
    assert_eq!(num(&patched["personalSharePercent"]), "68.0171");
    assert_eq!(patched["personalShareManual"], true);

    let cf = c.get("/api/cashflow").await;
    assert_eq!(d(&num(&cf["expense"])), d("15.95"));

    let flow = c.get("/api/cashflow/flow").await;
    assert_eq!(d(&num(&flow["expense"])), d("15.95"));

    let envelopes = c.get("/api/budgets").await;
    let env = envelopes
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["categoryId"] == groceries)
        .expect("groceries envelope");
    assert_eq!(d(&num(&env["spent"])), d("15.95"));

    let detail = c.get(&format!("/api/spending/category/{groceries}")).await;
    assert_eq!(d(&num(&detail["total"])), d("-15.95"));
    assert_eq!(
        num(&detail["transactions"][0]["personalSharePercent"]),
        "68.0171"
    );

    // 0% personal share counts as 0 EUR in budget.
    let zero_res = c
        .client
        .patch(&patch_path)
        .json(&json!({ "personalSharePercent": 0 }))
        .send()
        .await;
    assert_eq!(zero_res.status, 200, "{}", zero_res.text());
    let cf_zero = c.get("/api/cashflow").await;
    assert_eq!(d(&num(&cf_zero["expense"])), d("0"));

    // Resetting to null restores account default (100% on personal -> 23.45 EUR).
    let reset_res = c
        .client
        .patch(&patch_path)
        .json(&json!({ "personalSharePercent": null }))
        .send()
        .await;
    assert_eq!(reset_res.status, 200, "{}", reset_res.text());
    let reset = reset_res.json();
    assert!(reset.get("personalSharePercent").is_none());
    assert!(reset.get("personalShareManual").is_none());
    let cf_reset = c.get("/api/cashflow").await;
    assert_eq!(d(&num(&cf_reset["expense"])), d("23.45"));

    // On a 50/50 joint account, NULL falls back to 50%, while an explicit 100% override overrides it.
    let joint_tx = c
        .tx(
            &joint,
            "2026-01-11",
            "-100.00",
            "Joint Groceries",
            Some(groceries),
        )
        .await;
    let cf_joint_default = c.get("/api/cashflow").await;
    assert_eq!(d(&num(&cf_joint_default["expense"])), d("73.45")); // 23.45 + 50% of 100

    let joint_patch_path = format!("/api/transactions/{joint_tx}");
    let override_res = c
        .client
        .patch(&joint_patch_path)
        .json(&json!({ "personalSharePercent": 100 }))
        .send()
        .await;
    assert_eq!(override_res.status, 200, "{}", override_res.text());
    let cf_joint_override = c.get("/api/cashflow").await;
    assert_eq!(d(&num(&cf_joint_override["expense"])), d("123.45")); // 23.45 + 100% of 100
}

#[tokio::test]
async fn budget_all_time_and_custom_date_range_periods() {
    let c = ctx().await;

    // With no transactions yet, ALL falls back to 1970-01-01..today with an empty series.
    let empty_all = c.get("/api/cashflow?period=ALL").await;
    assert_eq!(empty_all["period"], "ALL");
    assert_eq!(empty_all["from"], "1970-01-01");
    assert_eq!(empty_all["to"], "2026-01-15");
    assert_eq!(empty_all["series"].as_array().unwrap().len(), 0);

    let checking = c.account("Main Checking", AccountType::Checking).await;
    let groceries = c.category("Groceries", "EXPENSE", None).await;
    let salary = c.category("Salary", "INCOME", None).await;

    // Transactions spanning 2024, 2025 and 2026.
    c.tx(
        &checking,
        "2024-06-10",
        "1000.00",
        "Old Salary",
        Some(salary),
    )
    .await;
    c.tx(
        &checking,
        "2024-06-12",
        "-200.00",
        "Old Market",
        Some(groceries),
    )
    .await;
    c.tx(
        &checking,
        "2025-11-15",
        "-150.00",
        "Nov Market",
        Some(groceries),
    )
    .await;
    c.tx(
        &checking,
        "2026-01-05",
        "2000.00",
        "Jan Salary",
        Some(salary),
    )
    .await;
    c.tx(
        &checking,
        "2026-01-10",
        "-50.00",
        "Jan Market",
        Some(groceries),
    )
    .await;

    // ALL (case-insensitive) spans earliest tx (2024-06-10) to today (2026-01-15).
    let cf_all = c.get("/api/cashflow?period=all").await;
    assert_eq!(cf_all["period"], "ALL");
    assert_eq!(cf_all["from"], "2024-06-10");
    assert_eq!(cf_all["to"], "2026-01-15");
    assert_eq!(d(&num(&cf_all["income"])), d("3000"));
    assert_eq!(d(&num(&cf_all["expense"])), d("400"));
    assert_eq!(d(&num(&cf_all["net"])), d("2600"));

    let flow_all = c.get("/api/cashflow/flow?period=ALL").await;
    assert_eq!(flow_all["period"], "ALL");
    assert_eq!(d(&num(&flow_all["income"])), d("3000"));
    assert_eq!(d(&num(&flow_all["expense"])), d("400"));

    let spending_all = c.get("/api/spending/by-category?period=ALL").await;
    assert_eq!(spending_all["period"], "ALL");
    assert_eq!(d(&num(&spending_all["totalExpense"])), d("400"));

    let detail_all = c
        .get(&format!("/api/spending/category/{groceries}?period=ALL"))
        .await;
    assert_eq!(detail_all["period"], "ALL");
    assert_eq!(d(&num(&detail_all["total"])), d("-400"));
    assert_eq!(detail_all["count"], 3);

    let txs_all = c.get("/api/transactions?period=ALL").await;
    assert_eq!(txs_all.as_array().unwrap().len(), 5);

    // Custom date range (2025-11-01..2025-12-31) includes only Nov Market (-150).
    let cf_custom = c
        .get("/api/cashflow?period=CUSTOM&from=2025-11-01&to=2025-12-31")
        .await;
    assert_eq!(cf_custom["period"], "CUSTOM");
    assert_eq!(cf_custom["from"], "2025-11-01");
    assert_eq!(cf_custom["to"], "2025-12-31");
    assert_eq!(d(&num(&cf_custom["income"])), d("0"));
    assert_eq!(d(&num(&cf_custom["expense"])), d("150"));

    let flow_custom = c
        .get("/api/cashflow/flow?from=2025-11-01&to=2025-12-31")
        .await;
    assert_eq!(flow_custom["period"], "CUSTOM");
    assert_eq!(d(&num(&flow_custom["expense"])), d("150"));

    let detail_custom = c
        .get(&format!(
            "/api/spending/category/{groceries}?from=2025-11-01&to=2025-12-31"
        ))
        .await;
    assert_eq!(detail_custom["period"], "CUSTOM");
    assert_eq!(d(&num(&detail_custom["total"])), d("-150"));
    assert_eq!(detail_custom["count"], 1);

    // Validation: from > to or incomplete custom range returns 400.
    assert_eq!(
        c.client
            .get("/api/cashflow?from=2026-01-15&to=2025-01-01")
            .send()
            .await
            .status,
        400
    );
    assert_eq!(
        c.client
            .get("/api/cashflow?from=2025-01-01")
            .send()
            .await
            .status,
        400
    );
    assert_eq!(
        c.client
            .get("/api/cashflow?period=CUSTOM")
            .send()
            .await
            .status,
        400
    );
}

/// A 50/50 account of alice and bob, the way the ownership table holds it.
async fn share_with(c: &Ctx, account: &Account, other: i64) {
    for member_id in [c.member, other] {
        picsou::db::query(
            "INSERT INTO account_ownership (account_id, member_id, share_percent, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $4)",
        )
        .bind(account.id)
        .bind(member_id)
        .bind(d("50"))
        .bind(epoch())
        .execute(&c.app.state.db)
        .await
        .unwrap();
    }
}

async fn exclude_from_net_worth(c: &Ctx, account: &Account) {
    picsou::db::query("UPDATE account SET exclude_from_net_worth = $1 WHERE id = $2")
        .bind(true)
        .bind(account.id)
        .execute(&c.app.state.db)
        .await
        .unwrap();
}

#[tokio::test]
async fn the_scope_reads_the_members_part_the_joint_pot_or_the_household() {
    let c = ctx().await;
    let (_, bob_id) = c.app.create_member("bob", "password-1234").await;
    let bob = c.app.login("bob", "password-1234").await;
    let own = c.account("Own", AccountType::Checking).await;
    let joint = c.account("Joint", AccountType::Checking).await;
    share_with(&c, &joint, bob_id).await;
    let vouchers = c.account("Vouchers", AccountType::Checking).await;
    exclude_from_net_worth(&c, &vouchers).await;
    let food = c.category("Meals", "EXPENSE", None).await;
    let moves = c.category("Moves", "TRANSFER", None).await;
    for scope in ["me", "joint", "household"] {
        let budget = c
            .client
            .post("/api/budgets")
            .json(&json!({ "categoryId": food, "monthlyLimit": 500, "scope": scope }))
            .send()
            .await;
        assert_eq!(budget.status, 201, "{}", budget.text());
    }
    c.tx(&joint, "2026-01-05", "-100.00", "Market", Some(food))
        .await;
    c.tx(&own, "2026-01-06", "-10.00", "Bakery", Some(food))
        .await;
    c.tx(&vouchers, "2026-01-07", "-25.00", "Canteen", Some(food))
        .await;
    // Topping the pot up is no income of the household.
    c.tx(&own, "2026-01-08", "-300.00", "To the pot", Some(moves))
        .await;
    c.tx(&joint, "2026-01-08", "300.00", "To the pot", Some(moves))
        .await;

    for (query, expected) in [
        ("", "85"),
        ("scope=me", "85"),
        ("scope=me&include_off_net_worth=false", "60"),
        ("scope=joint", "100"),
        ("scope=household", "135"),
        ("scope=household&include_off_net_worth=false", "110"),
    ] {
        let read = async |path: &str| c.client.get(&format!("{path}?{query}")).send().await.json();
        let expected = d(expected);
        let value = |v: &Value| d(&num(v)).normalize();
        let cashflow = read("/api/cashflow").await;
        assert_eq!(value(&cashflow["expense"]), expected, "{query}: {cashflow}");
        assert_eq!(value(&cashflow["income"]), Decimal::ZERO, "{query}");
        let spending = read("/api/spending/by-category").await;
        assert_eq!(
            value(&spending["totalExpense"]),
            expected,
            "{query}: {spending}"
        );
        let detail = read(&format!("/api/spending/category/{food}")).await;
        assert_eq!(value(&detail["total"]), -expected, "{query}: {detail}");
        let budgets = read("/api/budgets").await;
        assert_eq!(value(&budgets[0]["spent"]), expected, "{query}: {budgets}");
    }

    // Bob reads the pot through his own share, never alice's other accounts.
    for (query, expected) in [
        ("", "50"),
        ("scope=joint", "100"),
        ("scope=household", "100"),
    ] {
        let body = bob
            .get(&format!("/api/cashflow?{query}"))
            .send()
            .await
            .json();
        let expense = d(&num(&body["expense"])).normalize();
        assert_eq!(expense, d(expected), "{query}: {body}");
    }
    let bad = c.client.get("/api/cashflow?scope=nobody").send().await;
    assert_eq!(bad.status, 400);
}

#[tokio::test]
async fn the_scope_filters_and_weighs_the_recurring_series() {
    let c = ctx().await;
    let (_, bob_id) = c.app.create_member("bob", "password-1234").await;
    let own = c.account("Own", AccountType::Checking).await;
    let joint = c.account("Joint", AccountType::Checking).await;
    share_with(&c, &joint, bob_id).await;
    for date in ["2025-10-25", "2025-11-25", "2025-12-25"] {
        c.tx(&joint, date, "-80.00", "Shared Power", None).await;
        c.tx(&own, date, "-20.00", "Own Phone", None).await;
    }
    let detected = c.client.post("/api/recurring/detect").send().await.json();
    assert_eq!(detected["detected"], 2, "{detected}");
    // A yearly charge is never detected: the joint transaction of its name ties it to the pot.
    c.tx(&joint, "2025-10-15", "-900.00", "Property Tax", None)
        .await;
    for (label, cadence, amount) in [("By hand", "MONTHLY", -5), ("property tax", "YEARLY", -900)] {
        let manual = c
            .client
            .post("/api/recurring")
            .json(&json!({
                "label": label, "cadence": cadence, "expectedAmount": amount,
                "nextDueDate": "2026-01-28"
            }))
            .send()
            .await;
        assert_eq!(manual.status, 201, "{}", manual.text());
    }
    for series in c.get("/api/recurring").await.as_array().unwrap() {
        let path = format!("/api/recurring/{}/confirm", series["id"]);
        assert_eq!(c.client.post(&path).send().await.status, 200);
    }

    for (scope, expected) in [
        ("me", vec!["-900", "-40", "-20", "-5"]),
        ("joint", vec!["-900", "-80"]),
        ("household", vec!["-900", "-80", "-20", "-5"]),
    ] {
        for (path, amount) in [
            (format!("/api/recurring?scope={scope}"), "expectedAmount"),
            (
                format!("/api/recurring/calendar?horizonDays=15&scope={scope}"),
                "expectedAmount",
            ),
        ] {
            let body = c.get(&path).await;
            let mut amounts: Vec<Decimal> = body
                .as_array()
                .unwrap()
                .iter()
                .map(|s| d(&num(&s[amount])))
                .collect();
            amounts.sort();
            let expected: Vec<Decimal> = expected.iter().map(|v| d(v)).collect();
            assert_eq!(amounts, expected, "{path}: {body}");
        }
    }
}

#[tokio::test]
async fn a_series_tells_its_price_rise_and_its_monthly_provision() {
    let c = ctx().await;
    let (_, bob_id) = c.app.create_member("bob", "password-1234").await;
    let own = c.account("Own", AccountType::Checking).await;
    let joint = c.account("Joint", AccountType::Checking).await;
    share_with(&c, &joint, bob_id).await;
    for (date, stream, box_) in [
        ("2025-10-05", "-30.00", "-20.00"),
        ("2025-11-05", "-30.00", "-20.00"),
        ("2025-12-05", "-30.00", "-20.00"),
        ("2026-01-05", "-33.00", "-20.90"),
    ] {
        c.tx(&joint, date, stream, "Streamline", None).await;
        c.tx(&own, date, box_, "Fibrebox", None).await;
    }
    let detected = c.client.post("/api/recurring/detect").send().await.json();
    assert_eq!(detected["detected"], 2, "{detected}");
    // Two yearly charges are never linked: their name is enough.
    c.tx(&own, "2024-01-20", "-600.00", "Roof Insurance", None)
        .await;
    c.tx(&own, "2025-01-20", "-660.00", "Roof Insurance", None)
        .await;
    for (label, cadence, amount) in [
        ("Roof Insurance", "YEARLY", -660),
        ("Water", "QUARTERLY", -90),
        ("Rental income", "QUARTERLY", 300),
    ] {
        let created = c
            .client
            .post("/api/recurring")
            .json(&json!({
                "label": label, "cadence": cadence, "expectedAmount": amount,
                "nextDueDate": "2026-01-20"
            }))
            .send()
            .await;
        assert_eq!(created.status, 201, "{}", created.text());
    }

    let find = |body: &Value, label: &str| {
        body.as_array()
            .unwrap()
            .iter()
            .find(|s| s["label"] == label)
            .unwrap_or_else(|| panic!("{label}: {body}"))
            .clone()
    };
    // The share is the member's, the percentage is the price's.
    for (scope, rise, yearly) in [("me", "1.5", "18"), ("joint", "3", "36")] {
        let body = c.get(&format!("/api/recurring?scope={scope}")).await;
        let stream = find(&body, "Streamline");
        assert_eq!(amount(&stream["priceChangeAmount"]), d(rise), "{stream}");
        assert_eq!(amount(&stream["priceChangePercent"]), d("10"));
        assert_eq!(amount(&stream["annualizedImpact"]), d(yearly));
        assert!(stream.get("monthlyProvision").is_none());
    }
    let mine = c.get("/api/recurring").await;
    // 4.5% but less than a euro.
    assert!(
        find(&mine, "Fibrebox").get("priceChangeAmount").is_none(),
        "{mine}"
    );
    let roof = find(&mine, "Roof Insurance");
    assert_eq!(amount(&roof["priceChangeAmount"]), d("60"), "{roof}");
    assert_eq!(amount(&roof["annualizedImpact"]), d("60"));
    assert_eq!(amount(&roof["monthlyProvision"]), d("55"));
    assert_eq!(amount(&find(&mine, "Water")["monthlyProvision"]), d("30"));
    assert!(
        find(&mine, "Rental income")
            .get("monthlyProvision")
            .is_none()
    );
}

/// A JSON number, whatever its scale.
fn amount(v: &Value) -> Decimal {
    d(&num(v)).normalize()
}

#[tokio::test]
async fn the_couple_cockpit_averages_the_joint_pot_and_spreads_its_yearly_charges() {
    let c = ctx().await;
    let (_, bob_id) = c.app.create_member("bob", "password-1234").await;
    let bob = c.app.login("bob", "password-1234").await;
    let empty = bob.get("/api/budget/couple-balance").send().await;
    assert_eq!(empty.status, 200, "{}", empty.text());
    assert_eq!(empty.json()["jointAccounts"], json!([]));

    let own = c.account("Own", AccountType::Checking).await;
    let joint = c.account("Joint", AccountType::Checking).await;
    share_with(&c, &joint, bob_id).await;
    let food = c.category("Meals", "EXPENSE", None).await;
    let tax = c.category("Taxes", "EXPENSE", None).await;
    let salary = c.category("Pay", "INCOME", None).await;
    let moves = c.category("Moves", "TRANSFER", None).await;
    // Four complete cycles of history before January: the 12-month window covers those only.
    for month in ["2025-09", "2025-10", "2025-11", "2025-12"] {
        c.tx(&own, &format!("{month}-01"), "3000", "Salary", Some(salary))
            .await;
        c.tx(&joint, &format!("{month}-05"), "-400", "Market", Some(food))
            .await;
        c.tx(&joint, &format!("{month}-06"), "500", "Pot", Some(moves))
            .await;
        c.tx(
            &joint,
            &format!("{month}-07"),
            "-100",
            "Savings",
            Some(moves),
        )
        .await;
        // The member's own spending is none of the pot's business.
        c.tx(&own, &format!("{month}-08"), "-50", "Solo", Some(food))
            .await;
    }
    c.tx(&joint, "2025-11-15", "-1200", "Property Tax", Some(tax))
        .await;
    // The cycle under way is left out of the averages.
    c.tx(&joint, "2026-01-05", "-999", "Market", Some(food))
        .await;
    let created = c
        .client
        .post("/api/recurring")
        .json(&json!({
            "label": "Property Tax", "cadence": "YEARLY", "expectedAmount": -1200,
            "nextDueDate": "2026-11-15"
        }))
        .send()
        .await;
    assert_eq!(created.status, 201, "{}", created.text());

    let b = c.get("/api/budget/couple-balance").await;
    assert_eq!(amount(&b["jointBalance"]), d("1000"), "{b}");
    assert_eq!(b["jointAccounts"][0]["name"], "Joint");
    assert_eq!(amount(&b["jointAccounts"][0]["sharePercent"]), d("50"));
    assert_eq!(amount(&b["monthlyProvision"]), d("100"));
    assert_eq!(b["provisions"][0]["label"], "Property Tax");
    assert_eq!(amount(&b["monthlyIncome"]), d("3000"));
    assert_eq!(b["incomeMonthsCovered"], 4);
    // 3 months: 3 x 400 + the 1200 tax; without it the pot costs 400, plus 100 set aside.
    let three = &b["windows"][0];
    assert_eq!(three["months"], 3);
    assert_eq!(amount(&three["burnRate"]), d("800"), "{three}");
    assert_eq!(amount(&three["everydayRate"]), d("400"));
    assert_eq!(amount(&three["monthlyNeed"]), d("500"));
    assert_eq!(amount(&three["equalContribution"]), d("250"));
    assert_eq!(amount(&three["runwayMonths"]), d("1.3"));
    // A tie: both categories cost 400 a month over the window.
    assert_eq!(three["categories"].as_array().unwrap().len(), 2);
    assert_eq!(amount(&three["categories"][0]["monthlyAmount"]), d("400"));
    // 500 paid in each month; what leaves for a personal account is no funding.
    assert_eq!(amount(&three["monthlyFunding"]), d("500"));
    assert_eq!(amount(&three["monthlyDelta"]), Decimal::ZERO);
    let year = &b["windows"][2];
    assert_eq!(
        (&year["months"], &year["monthsCovered"]),
        (&json!(12), &json!(4))
    );
    assert_eq!(amount(&year["burnRate"]), d("700"));
    assert_eq!(b["tricounts"], json!([]));

    // Bob sees the pot, and none of alice's own income.
    let his = bob.get("/api/budget/couple-balance").send().await.json();
    assert_eq!(amount(&his["windows"][0]["burnRate"]), d("800"), "{his}");
    assert_eq!(amount(&his["monthlyIncome"]), Decimal::ZERO);

    // Back from the joint savings: the pot moved its own money. A salary paid into it does count,
    // and so does a transfer no joint account sent.
    let livret = c.account("Joint savings", AccountType::LivretA).await;
    share_with(&c, &livret, bob_id).await;
    c.tx(&livret, "2025-12-18", "-300", "Back", Some(moves))
        .await;
    c.tx(&joint, "2025-12-20", "300", "Back", Some(moves)).await;
    c.tx(&joint, "2025-12-21", "90", "Bonus", Some(salary))
        .await;
    c.tx(&joint, "2025-12-26", "300", "Extra", Some(moves))
        .await;
    let topped = c.get("/api/budget/couple-balance").await;
    let three = &topped["windows"][0];
    assert_eq!(amount(&three["monthlyFunding"]), d("630"), "{three}");
    assert_eq!(amount(&three["monthlyDelta"]), d("130"));
}

/// Date, type, amount, status, label, then the transactions linked to it.
type TricountEntry<'a> = (
    &'a str,
    &'a str,
    &'a str,
    &'a str,
    &'a str,
    [Option<i64>; 2],
);

async fn tricount(c: &Ctx, entries: &[TricountEntry<'_>]) {
    let db = &c.app.state.db;
    let connection: i64 = picsou::db::query_scalar(
        "INSERT INTO tricount_connection (member_id, public_key, title, self_alias) \
         VALUES ($1, 'synthetic', 'Home', 'Alice') RETURNING id",
    )
    .bind(c.member)
    .fetch_one(db)
    .await
    .unwrap();
    for (date, kind, total, status, label, linked) in entries {
        let entry: i64 = picsou::db::query_scalar(
            "INSERT INTO tricount_entry (connection_id, external_uuid, entry_date, entry_type, \
             description, payer_name, total_amount, self_share, other_share, match_status, \
             matched_transaction_id, split_transaction_id) \
             VALUES ($1, $2, $3, $4, $2, 'Bob', $5, 0, 0, $6, $7, $8) RETURNING id",
        )
        .bind(connection)
        .bind(*label)
        .bind(day(date))
        .bind(*kind)
        .bind(d(total))
        .bind(*status)
        .bind(linked[0])
        .bind(linked[1])
        .fetch_one(db)
        .await
        .unwrap();
        for tx in linked.iter().flatten() {
            picsou::db::query(
                "INSERT INTO tricount_entry_transaction (entry_id, transaction_id) VALUES ($1, $2)",
            )
            .bind(entry)
            .bind(*tx)
            .execute(db)
            .await
            .unwrap();
        }
    }
}

#[tokio::test]
async fn the_couple_cockpit_breaks_the_tricount_down_and_never_counts_a_joint_expense_twice() {
    let c = ctx().await;
    let (_, bob_id) = c.app.create_member("bob", "password-1234").await;
    let bob = c.app.login("bob", "password-1234").await;
    let own = c.account("Own", AccountType::Checking).await;
    let food = c.category("Meals", "EXPENSE", None).await;
    let trips = c.category("Trips", "EXPENSE", None).await;
    let meal = c.tx(&own, "2025-11-10", "-90", "Bistro", Some(food)).await;
    let voucher = c.tx(&own, "2025-11-11", "-10", "Voucher", None).await;
    let card = c.tx(&own, "2025-11-11", "-20", "Card", Some(food)).await;
    let joint = c.account("Joint", AccountType::Checking).await;
    let train = c
        .tx(&joint, "2025-12-03", "-60", "Train", Some(trips))
        .await;
    tricount(
        &c,
        &[
            (
                "2025-11-10",
                "NORMAL",
                "90",
                "MATCHED_EXACT",
                "meal",
                [Some(meal), None],
            ),
            // Paid in two: the first payment has no category, the second one does.
            (
                "2025-11-11",
                "NORMAL",
                "30",
                "MATCHED_FUZZY",
                "split",
                [Some(voucher), Some(card)],
            ),
            (
                "2025-12-03",
                "NORMAL",
                "60",
                "MATCHED_EXACT",
                "train",
                [Some(train), None],
            ),
            (
                "2025-12-04",
                "NORMAL",
                "10",
                "NEEDS_REVIEW",
                "loose",
                [None, None],
            ),
            (
                "2025-12-05",
                "NORMAL",
                "500",
                "IGNORED",
                "ignored",
                [None, None],
            ),
            (
                "2025-12-06",
                "BALANCE",
                "500",
                "SETTLEMENT",
                "settled",
                [None, None],
            ),
            (
                "2025-12-07",
                "INCOME",
                "500",
                "NEEDS_REVIEW",
                "refund",
                [None, None],
            ),
            // The cycle under way.
            (
                "2026-01-05",
                "NORMAL",
                "500",
                "NEEDS_REVIEW",
                "today",
                [None, None],
            ),
        ],
    )
    .await;
    let bars = |list: &Value| -> Vec<(Value, Decimal)> {
        list.as_array()
            .unwrap()
            .iter()
            .map(|c| (c["name"].clone(), amount(&c["monthlyAmount"])))
            .collect()
    };

    // No joint account yet: the Tricount has its own two complete cycles.
    let alone = c.get("/api/budget/couple-balance").await;
    let three = &alone["windows"][0];
    assert_eq!(three["tricountMonthsCovered"], 2, "{three}");
    assert_eq!(amount(&three["tricountMonthlyAvg"]), d("95"));
    let tricount = vec![
        (json!("Meals"), d("60")),
        (json!("Trips"), d("30")),
        (Value::Null, d("5")),
    ];
    assert_eq!(bars(&three["tricountCategories"]), tricount);
    assert_eq!(three["tricountCategories"][0]["categoryId"], food);
    assert_eq!(bars(&three["combinedCategories"]), tricount);

    // Shared, the account brings the train with it: 60 over its single complete cycle, once.
    share_with(&c, &joint, bob_id).await;
    c.tx(&joint, "2025-12-08", "-40", "Market", Some(food))
        .await;
    let both = c.get("/api/budget/couple-balance").await;
    let three = &both["windows"][0];
    assert_eq!(three["monthsCovered"], 1, "{three}");
    assert_eq!(bars(&three["tricountCategories"]), tricount);
    assert_eq!(
        bars(&three["combinedCategories"]),
        vec![
            (json!("Meals"), d("100")),
            (json!("Trips"), d("60")),
            (Value::Null, d("5")),
        ]
    );

    // Her Tricount is none of Bob's.
    let his = bob.get("/api/budget/couple-balance").send().await.json();
    assert_eq!(his["windows"][0]["tricountCategories"], json!([]), "{his}");
    assert_eq!(
        amount(&his["windows"][0]["tricountMonthlyAvg"]),
        Decimal::ZERO
    );
}

#[tokio::test]
async fn insights_give_the_safe_to_spend_both_savings_rates_and_the_top_merchants() {
    let c = ctx().await;
    let (_, bob_id) = c.app.create_member("bob", "password-1234").await;
    let own = c.account("Own", AccountType::Checking).await;
    let joint = c.account("Joint", AccountType::Checking).await;
    share_with(&c, &joint, bob_id).await;
    c.account("Livret", AccountType::LivretA).await;
    let loan = c.account("Home loan", AccountType::Loan).await;
    share_with(&c, &loan, bob_id).await;
    // 1200.00 over 12 months at 0%: 100.00 of principal on the 10th of each month.
    picsou::db::query(
        "INSERT INTO debt (account_id, member_id, borrowed_amount, interest_rate, start_date, end_date) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(loan.id)
    .bind(c.member)
    .bind(d("1200"))
    .bind(d("0"))
    .bind(day("2025-06-10"))
    .bind(day("2026-06-10"))
    .execute(&c.app.state.db)
    .await
    .unwrap();

    let food = c.category("Meals", "EXPENSE", None).await;
    let salary = c.category("Pay", "INCOME", None).await;
    c.tx(&own, "2026-01-02", "1000", "Acme Payroll", Some(salary))
        .await;
    c.tx(&own, "2026-01-03", "-60", "Corner Shop", Some(food))
        .await;
    c.tx(&own, "2026-01-04", "-60", "CORNER SHOP", Some(food))
        .await;
    c.tx(&own, "2026-01-05", "20", "Corner Shop", Some(food))
        .await;
    c.tx(&joint, "2026-01-06", "-200", "Bookstall", Some(food))
        .await;
    // Today is the 15th: the previous cycle compares over its first fifteen days only.
    c.tx(&own, "2025-12-10", "-80", "Corner Shop", Some(food))
        .await;
    c.tx(&own, "2025-12-28", "-500", "Corner Shop", Some(food))
        .await;
    for (label, due, amount) in [
        ("Phone", "2026-01-20", -30),
        ("Rent", "2026-01-31", -400),
        ("Next cycle", "2026-02-01", -70),
        ("Bonus", "2026-01-25", 900),
    ] {
        let created = c
            .client
            .post("/api/recurring")
            .json(&json!({
                "label": label, "cadence": "MONTHLY", "expectedAmount": amount, "nextDueDate": due
            }))
            .send()
            .await;
        assert_eq!(created.status, 201, "{}", created.text());
    }

    let me = c.get("/api/budget/insights").await;
    let safe = &me["safeToSpend"];
    // 1000 of her own and half the pot; neither the savings nor the loan is money to spend.
    assert_eq!(amount(&safe["liquidCheckingBalance"]), d("1500"), "{me}");
    assert_eq!(amount(&safe["upcomingRecurringExpenses"]), d("430"));
    assert_eq!(amount(&safe["safeToSpend"]), d("1070"));
    assert_eq!(safe["cycleEnd"], "2026-01-31");
    assert_eq!(safe["daysRemainingInCycle"], 17);
    assert_eq!(amount(&safe["dailySafeToSpend"]), d("62.94"));
    // Income 1000, spent 60 + 60 - 20 + 200/2; half of the 100.00 of principal is hers.
    let savings = &me["savings"];
    assert_eq!(amount(&savings["liquidSavingsRate"]), d("0.8"), "{me}");
    assert_eq!(savings["hasMortgage"], true);
    assert_eq!(amount(&savings["mortgagePrincipalAmortized"]), d("50"));
    assert_eq!(amount(&savings["patrimonialSavingsRate"]), d("0.85"));
    let top = me["topMerchants"].as_array().unwrap();
    assert_eq!(top.len(), 2, "{me}");
    let shop = top.iter().find(|m| m["visits"] == 2).expect("the shop");
    assert_eq!(amount(&shop["total"]), d("100"));
    assert_eq!(amount(&shop["deltaPercent"]), d("25"));
    let stall = top.iter().find(|m| m["visits"] == 1).expect("the stall");
    assert!(stall.get("deltaPercent").is_none(), "{stall}");

    let pot = c.get("/api/budget/insights?scope=joint").await;
    assert_eq!(
        amount(&pot["safeToSpend"]["liquidCheckingBalance"]),
        d("1000"),
        "{pot}"
    );
    assert_eq!(
        amount(&pot["savings"]["mortgagePrincipalAmortized"]),
        d("100")
    );
    assert!(pot["savings"].get("liquidSavingsRate").is_none());
    assert_eq!(amount(&pot["topMerchants"][0]["total"]), d("200"));
    // A finished cycle: nothing before it, and the whole of December.
    let december = c.get("/api/budget/insights?anchor=2025-12-15").await;
    assert_eq!(amount(&december["topMerchants"][0]["total"]), d("580"));
}

#[tokio::test]
async fn the_forecast_puts_each_charge_in_its_month_and_averages_the_rest() {
    let c = ctx().await;
    let own = c.account("Own", AccountType::Checking).await;
    c.account("Livret", AccountType::LivretA).await;
    let food = c.category("Meals", "EXPENSE", None).await;
    let tax = c.category("Taxes", "EXPENSE", None).await;
    let moves = c.category("Moves", "TRANSFER", None).await;
    for month in ["2025-10", "2025-11", "2025-12"] {
        c.tx(
            &own,
            &format!("{month}-05"),
            "-310.00",
            "Market",
            Some(food),
        )
        .await;
        c.tx(&own, &format!("{month}-06"), "-500", "Savings", Some(moves))
            .await;
    }
    // The payment of a series, and a month that is not over: neither is everyday spending.
    c.tx(&own, "2025-10-15", "-900.00", "Property Tax", Some(tax))
        .await;
    c.tx(&own, "2026-01-03", "-777", "Market", Some(food)).await;
    for (label, cadence, amount, due) in [
        ("Salary", "MONTHLY", "2000.00", "2026-01-28"),
        ("Rent", "MONTHLY", "-800.10", "2026-01-31"),
        ("Water", "QUARTERLY", "-90.05", "2026-02-10"),
        ("Property Tax", "YEARLY", "-900.00", "2026-10-15"),
    ] {
        let created = c
            .client
            .post("/api/recurring")
            .json(&json!({
                "label": label, "cadence": cadence, "expectedAmount": d(amount), "nextDueDate": due
            }))
            .send()
            .await;
        assert_eq!(created.status, 201, "{}", created.text());
    }

    let b = c.get("/api/budget/forecast").await;
    let months = b["months"].as_array().unwrap();
    assert_eq!(months.len(), 12, "{b}");
    // The current account alone, without the savings.
    assert_eq!(amount(&b["startingBalance"]), d("1000"));
    assert_eq!(amount(&b["averageVariableExpenses"]), d("310"));
    assert_eq!(b["monthsCovered"], 3);
    // Today is the 15th: 17 days of 31 are left.
    let january = &months[0];
    assert_eq!(january["month"], "2026-01-01");
    assert_eq!(amount(&january["projectedIncome"]), d("2000"));
    assert_eq!(amount(&january["projectedFixedExpenses"]), d("800.1"));
    assert_eq!(amount(&january["projectedVariableExpenses"]), d("170"));
    assert_eq!(amount(&january["projectedNet"]), d("1029.9"));
    assert_eq!(amount(&january["projectedEndingBalance"]), d("2029.9"));
    let february = &months[1];
    assert_eq!(amount(&february["projectedFixedExpenses"]), d("890.15"));
    assert_eq!(amount(&february["projectedEndingBalance"]), d("2829.75"));
    assert_eq!(february["dueItems"][0]["label"], "Water");
    assert_eq!(amount(&february["dueItems"][0]["amount"]), d("90.05"));
    // The rent of the 31st is clamped, never skipped, and the tax peaks in October only.
    for (index, month) in months.iter().enumerate() {
        let fixed = amount(&month["projectedFixedExpenses"]);
        let expected = match index {
            1 | 4 | 7 | 10 => "890.15",
            9 => "1700.1",
            _ => "800.1",
        };
        assert_eq!(fixed, d(expected), "{month}");
    }
    assert_eq!(months[9]["dueItems"][0]["label"], "Property Tax");
    assert_eq!(months[9]["dueItems"][0]["dueDate"], "2026-10-15");
    assert_eq!(months[0]["dueItems"], json!([]));

    let fixed_only = c
        .get("/api/budget/forecast?months=1&include_variable=false")
        .await;
    assert_eq!(fixed_only["months"].as_array().unwrap().len(), 1);
    assert_eq!(
        amount(&fixed_only["months"][0]["projectedEndingBalance"]),
        d("2199.9")
    );
    for months in ["0", "25", "x"] {
        let path = format!("/api/budget/forecast?months={months}");
        assert_eq!(c.client.get(&path).send().await.status, 400, "{path}");
    }
}

#[tokio::test]
async fn the_joint_forecast_lives_on_what_the_partners_transfer() {
    let c = ctx().await;
    let (_, bob_id) = c.app.create_member("bob", "password-1234").await;
    let own = c.account("Own", AccountType::Checking).await;
    let joint = c.account("Joint", AccountType::Checking).await;
    share_with(&c, &joint, bob_id).await;
    let food = c.category("Meals", "EXPENSE", None).await;
    let moves = c.category("Moves", "TRANSFER", None).await;
    for month in ["2025-10", "2025-11", "2025-12"] {
        c.tx(&joint, &format!("{month}-01"), "930", "Pot", Some(moves))
            .await;
        c.tx(&joint, &format!("{month}-05"), "-620", "Market", Some(food))
            .await;
        c.tx(&own, &format!("{month}-07"), "-50", "Solo", Some(food))
            .await;
    }
    let b = c
        .get("/api/budget/forecast?scope=joint&months=2&include_variable=true")
        .await;
    assert_eq!(amount(&b["startingBalance"]), d("1000"), "{b}");
    let january = &b["months"][0];
    assert_eq!(amount(&january["projectedIncome"]), d("510"));
    assert_eq!(amount(&january["projectedVariableExpenses"]), d("340"));
    let february = &b["months"][1];
    assert_eq!(amount(&february["projectedIncome"]), d("930"));
    assert_eq!(amount(&february["projectedEndingBalance"]), d("1480"));

    // A member outside the pot reads none of it.
    c.app.create_member("carol", "password-1234").await;
    let carol = c.app.login("carol", "password-1234").await;
    let hers = carol
        .get("/api/budget/forecast?scope=household")
        .send()
        .await;
    assert_eq!(hers.status, 200, "{}", hers.text());
    let hers = hers.json();
    assert_eq!(amount(&hers["startingBalance"]), Decimal::ZERO);
    assert_eq!(
        amount(&hers["months"][11]["projectedEndingBalance"]),
        Decimal::ZERO
    );
}

#[tokio::test]
async fn every_view_answers_on_an_empty_member_and_refuses_impossible_ranges() {
    let c = ctx().await;
    let views = [
        "/api/cashflow",
        "/api/cashflow/flow",
        "/api/spending/by-category",
        "/api/allocation",
        "/api/budget/insights",
        "/api/budget/forecast",
        "/api/budget/couple-balance",
        "/api/budgets",
        "/api/recurring",
        "/api/recurring/calendar",
        "/api/recurring/activity",
    ];
    // Nothing at all, then one account without a transaction.
    for step in 0..2 {
        for view in views {
            for scope in ["me", "joint", "household"] {
                for range in [
                    "",
                    "&period=YTD",
                    "&period=ALL",
                    "&period=CUSTOM&from=2026-01-15&to=2026-01-15",
                    "&from=2031-01-01&to=2031-12-31",
                    "&include_off_net_worth=false",
                ] {
                    let path = format!("{view}?scope={scope}{range}");
                    let answer = c.client.get(&path).send().await;
                    assert_eq!(answer.status, 200, "{step} {path}: {}", answer.text());
                }
            }
        }
        c.account("Empty", AccountType::Checking).await;
    }
    for view in &views[..5] {
        for range in [
            "period=CUSTOM",
            "from=2026-01-31&to=2026-01-01",
            "from=2026-01-01",
            "from=-5000-01-01&to=2026-01-01",
            "from=2026-01-01&to=%2B200000-01-01",
            "anchor=-5000-01-01",
        ] {
            let answer = c.client.get(&format!("{view}?{range}")).send().await;
            assert_eq!(answer.status, 400, "{view}?{range}: {}", answer.text());
        }
    }
}

#[tokio::test]
async fn each_scope_has_its_own_envelopes() {
    let c = ctx().await;
    let (_, bob_id) = c.app.create_member("bob", "password-1234").await;
    let own = c.account("Own", AccountType::Checking).await;
    let joint = c.account("Joint", AccountType::Checking).await;
    share_with(&c, &joint, bob_id).await;
    let food = c.category("Meals", "EXPENSE", None).await;
    c.tx(&own, "2026-01-05", "-30", "Market", Some(food)).await;
    c.tx(&joint, "2026-01-06", "-100", "Market", Some(food))
        .await;

    let create = |body: Value| c.client.post("/api/budgets").json(&body).send();
    // No scope is the member's own, as before.
    for (body, scope, spent) in [
        (json!({"categoryId": food, "monthlyLimit": 200}), "me", "80"),
        (
            json!({"categoryId": food, "monthlyLimit": 400, "scope": "joint"}),
            "joint",
            "100",
        ),
    ] {
        let r = create(body.clone()).await;
        assert_eq!(r.status, 201, "{}", r.text());
        assert_eq!(r.json()["scope"], scope);
        assert_eq!(amount(&r.json()["spent"]), d(spent), "{}", r.text());
        assert_eq!(create(body).await.status, 400, "one per category and scope");
    }
    let refused = create(json!({"categoryId": food, "monthlyLimit": 1, "scope": "ours"})).await;
    assert_eq!(refused.status, 400);

    let mine = c.get("/api/budgets").await;
    assert_eq!(mine.as_array().unwrap().len(), 1);
    assert_eq!(amount(&mine[0]["monthlyLimit"]), d("200"));
    let pot = c.get("/api/budgets?scope=joint").await;
    assert_eq!(pot.as_array().unwrap().len(), 1);
    assert_eq!(amount(&pot[0]["monthlyLimit"]), d("400"));
    assert_eq!(amount(&pot[0]["spent"]), d("100"));
    assert_eq!(c.get("/api/budgets?scope=household").await, json!([]));

    // An edit stays in its scope whatever the body says.
    let id = pot[0]["id"].as_i64().unwrap();
    let edited = c
        .client
        .put(&format!("/api/budgets/{id}"))
        .json(&json!({"categoryId": food, "monthlyLimit": 450}))
        .send()
        .await;
    assert_eq!(edited.status, 200, "{}", edited.text());
    assert_eq!(edited.json()["scope"], "joint");
    assert_eq!(
        amount(&c.get("/api/budgets").await[0]["monthlyLimit"]),
        d("200")
    );
}

#[tokio::test]
async fn the_envelopes_follow_the_period_on_screen() {
    let c = ctx().await;
    let own = c.account("Own", AccountType::Checking).await;
    let food = c.category("Meals", "EXPENSE", None).await;
    // The clock is on 15 January 2026.
    for (day, spent) in [
        ("2025-10-20", "-10"),
        ("2025-11-10", "-150"),
        ("2025-12-10", "-60"),
        ("2026-01-05", "-20"),
    ] {
        c.tx(&own, day, spent, "Market", Some(food)).await;
    }
    let made = c
        .client
        .post("/api/budgets")
        .json(&json!({"categoryId": food, "monthlyLimit": 200, "rolloverEnabled": true}))
        .send()
        .await;
    assert_eq!(made.status, 201, "{}", made.text());
    picsou::db::query("UPDATE budget SET created_at = $1")
        .bind(chrono::DateTime::from_timestamp(1_759_276_800, 0).unwrap()) // 2025-10-01
        .execute(&c.app.state.db)
        .await
        .unwrap();

    // (range asked, from, to, spent, carried over, limit, part of the cycle gone by)
    for (range, from, to, spent, carried, limit, today) in [
        ("", "2026-01-01", "2026-01-31", "20", "140", "340", true),
        (
            "?period=CYCLE&anchor=2025-12-20",
            "2025-12-01",
            "2025-12-31",
            "60",
            "50",
            "250",
            false,
        ),
        (
            "?period=CUSTOM&from=2025-11-01&to=2026-01-31",
            "2025-11-01",
            "2026-01-31",
            "230",
            "0",
            "600",
            false,
        ),
        // A month begun counts in full, and the year so far is no cycle.
        (
            "?period=YTD",
            "2026-01-01",
            "2026-01-15",
            "20",
            "0",
            "200",
            false,
        ),
        (
            "?period=ALL",
            "2025-10-20",
            "2026-01-15",
            "240",
            "0",
            "600",
            false,
        ),
    ] {
        let list = c.get(&format!("/api/budgets{range}")).await;
        let envelope = &list[0];
        assert_eq!(envelope["cycleStart"], from, "{range}");
        assert_eq!(envelope["cycleEnd"], to, "{range}");
        assert_eq!(amount(&envelope["spent"]), d(spent), "{range}");
        assert_eq!(amount(&envelope["rolloverAmount"]), d(carried), "{range}");
        assert_eq!(amount(&envelope["effectiveLimit"]), d(limit), "{range}");
        assert_eq!(
            amount(&envelope["remaining"]),
            d(limit) - d(spent),
            "{range}"
        );
        // The limit of one month stays readable, for the form.
        assert_eq!(amount(&envelope["monthlyLimit"]), d("200"), "{range}");
        assert_eq!(
            envelope.get("cycleProgressPercent").is_some(),
            today,
            "{range}"
        );
    }
    let refused = c.client.get("/api/budgets?period=CUSTOM").send().await;
    assert_eq!(refused.status, 400);
}

#[tokio::test]
async fn an_envelope_carries_what_the_cycle_before_left_in_its_own_scope() {
    let c = ctx().await;
    let (_, bob_id) = c.app.create_member("bob", "password-1234").await;
    let joint = c.account("Joint", AccountType::Checking).await;
    share_with(&c, &joint, bob_id).await;
    let food = c.category("Meals", "EXPENSE", None).await;
    let snacks = c.category("Snacks", "EXPENSE", Some(food)).await;
    let rent = c.category("Rent", "EXPENSE", None).await;
    // The clock is in January 2026: the cycle before is December.
    c.tx(&joint, "2025-12-10", "-60.25", "Market", Some(food))
        .await;
    c.tx(&joint, "2025-12-11", "-40", "Chips", Some(snacks))
        .await;
    c.tx(&joint, "2025-11-30", "-999", "Too old", Some(food))
        .await;
    c.tx(&joint, "2026-01-05", "-250", "Market", Some(food))
        .await;
    c.tx(&joint, "2025-12-02", "-900", "Landlord", Some(rent))
        .await;

    let create = async |body: Value| {
        let r = c.client.post("/api/budgets").json(&body).send().await;
        assert_eq!(r.status, 201, "{}", r.text());
        r.json()
    };
    let plain = create(json!({"categoryId": food, "monthlyLimit": 200})).await;
    assert_eq!(plain["kind"], "FLEX");
    assert_eq!(plain["rolloverEnabled"], false);
    assert_eq!(amount(&plain["effectiveLimit"]), d("200"));
    let young = create(json!({
        "categoryId": food, "monthlyLimit": 200, "scope": "joint", "rolloverEnabled": true
    }))
    .await;
    // It did not exist in December: it has nothing to carry.
    assert_eq!(amount(&young["rolloverAmount"]), d("0"));
    create(json!({
        "categoryId": rent, "monthlyLimit": 800, "kind": "FIXED", "rolloverEnabled": true
    }))
    .await;
    let refused = c
        .client
        .post("/api/budgets")
        .json(&json!({"categoryId": rent, "monthlyLimit": 1, "kind": "ODD", "scope": "joint"}))
        .send()
        .await;
    assert_eq!(refused.status, 400);
    picsou::db::query("UPDATE budget SET created_at = $1")
        .bind(chrono::DateTime::from_timestamp(1_764_547_200, 0).unwrap()) // 2025-12-01
        .execute(&c.app.state.db)
        .await
        .unwrap();

    // 200 - 100.25 left by the whole subtree, at 100% of the joint account.
    let pot = &c.get("/api/budgets?scope=joint").await[0];
    assert_eq!(amount(&pot["rolloverAmount"]), d("99.75"));
    assert_eq!(amount(&pot["monthlyLimit"]), d("200"));
    assert_eq!(amount(&pot["effectiveLimit"]), d("299.75"));
    assert_eq!(amount(&pot["remaining"]), d("49.75"));
    assert_eq!(amount(&pot["percent"]), d("83.40"));
    assert_eq!(pot["overBudget"], false);

    let mine = c.get("/api/budgets").await;
    let own = |category: i64| {
        mine.as_array()
            .unwrap()
            .iter()
            .find(|b| b["categoryId"] == category)
            .unwrap()
            .clone()
    };
    // Without the rollover nothing is carried, and the cap stays the limit.
    assert_eq!(amount(&own(food)["rolloverAmount"]), d("0"));
    assert_eq!(amount(&own(food)["effectiveLimit"]), d("200"));
    assert_eq!(own(rent)["kind"], "FIXED");
    assert_eq!(amount(&own(rent)["rolloverAmount"]), d("350"));

    // An edit that names neither keeps both, and answers as the list does.
    let id = pot["id"].as_i64().unwrap();
    let put = async |body: Value| {
        let r = c
            .client
            .put(&format!("/api/budgets/{id}"))
            .json(&body)
            .send()
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        r.json()
    };
    let edited = put(json!({"categoryId": food, "monthlyLimit": 100})).await;
    assert_eq!(edited["rolloverEnabled"], true);
    // December went over this limit: an overspend is not carried.
    assert_eq!(amount(&edited["rolloverAmount"]), d("0"));
    assert_eq!(edited["overBudget"], true);
    let edited = put(json!({
        "categoryId": food, "monthlyLimit": 100, "kind": "FIXED", "rolloverEnabled": false
    }))
    .await;
    assert_eq!(edited["kind"], "FIXED");
    assert_eq!(edited["rolloverEnabled"], false);

    let elapsed = c.app.state.clock.today();
    let expected =
        (d(&chrono::Datelike::day(&elapsed).to_string()) * d("100") / d("31")).round_dp(2);
    assert_eq!(amount(&own(food)["cycleProgressPercent"]), expected);
}

#[tokio::test]
async fn a_closed_account_keeps_its_spending_and_leaves_what_is_left_to_live_on() {
    let c = ctx().await;
    let (_, bob_id) = c.app.create_member("bob", "password-1234").await;
    let old = c.account("Old joint", AccountType::Checking).await;
    let joint = c.account("Joint", AccountType::Checking).await;
    for account in [&old, &joint] {
        share_with(&c, account, bob_id).await;
    }
    let food = c.category("Meals", "EXPENSE", None).await;
    for (account, month, shop) in [
        (&old, "2025-10", "Baker"),
        (&old, "2025-11", "Grocer"),
        (&joint, "2025-12", "Market"),
    ] {
        c.tx(account, &format!("{month}-05"), "-300", shop, Some(food))
            .await;
        // A subscription the old account paid for, never moved to the new one.
        if account.id == old.id {
            c.tx(account, &format!("{month}-09"), "-12", "Streamline", None)
                .await;
        }
    }
    c.tx(&old, "2025-09-09", "-12", "Streamline", None).await;
    let detected = c.client.post("/api/recurring/detect").send().await;
    assert_eq!(detected.status, 200, "{}", detected.text());
    let id = c.get("/api/recurring").await[0]["id"].as_i64().unwrap();
    let confirmed = c
        .client
        .post(&format!("/api/recurring/{id}/confirm"))
        .send()
        .await;
    assert_eq!(confirmed.status, 200, "{}", confirmed.text());
    let due = |v: &Value| amount(&v["months"][1]["projectedFixedExpenses"]);
    assert_eq!(due(&c.get("/api/budget/forecast").await), d("6"));

    let closed = c
        .client
        .patch(&format!("/api/accounts/{}", old.id))
        .json(&json!({"status": "CLOSED", "closedAt": "2025-12-01"}))
        .send()
        .await;
    assert_eq!(closed.status, 200, "{}", closed.text());

    // Half of the one joint account left, where the two weighed 1000.
    let forecast = c.get("/api/budget/forecast").await;
    assert_eq!(amount(&forecast["startingBalance"]), d("500"), "{forecast}");
    assert_eq!(amount(&forecast["averageVariableExpenses"]), d("150"));
    assert_eq!(due(&forecast), Decimal::ZERO, "{forecast}");
    let couple = c.get("/api/budget/couple-balance").await;
    assert_eq!(couple["jointAccounts"].as_array().unwrap().len(), 1);
    assert_eq!(amount(&couple["jointBalance"]), d("1000"));
    // The market cost 300 a month over the window, two of the three months on the closed account.
    let market = &couple["windows"][0]["categories"][0];
    assert_eq!(amount(&market["monthlyAmount"]), d("300"), "{couple}");
}

/// The id of a category the member was given at the start.
async fn seeded(c: &Ctx, name: &str) -> i64 {
    let all = c.get("/api/categories").await;
    all.as_array()
        .unwrap()
        .iter()
        .find(|category| category["name"] == name)
        .unwrap_or_else(|| panic!("no {name} category"))["id"]
        .as_i64()
        .unwrap()
}

#[tokio::test]
async fn an_early_salary_counts_in_the_cycle_it_pays() {
    let mut c = ctx().await;
    let bank = c.account("Bank", AccountType::Checking).await;
    let salary = seeded(&c, "Salaire").await;
    // Today is the 15th of January 2026: the cycle runs from 27 December to 26 January.
    let settings = |snap: i32| json!({"cycleStartDay": 27, "paydaySnapDays": snap, "aiMode": "SUGGEST", "aiConfidenceThreshold": 75});
    let set = async |c: &Ctx, snap: i32| {
        let r = c
            .client
            .put("/api/budget/settings")
            .json(&settings(snap))
            .send()
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
    };
    set(&c, 3).await;
    c.tx(&bank, "2025-11-27", "2000", "Acme", Some(salary))
        .await;
    // 27 December is a Saturday.
    c.tx(&bank, "2025-12-26", "2100", "Acme", Some(salary))
        .await;
    c.tx(&bank, "2025-12-26", "40", "Flea market", None).await;
    c.tx(&bank, "2025-12-23", "5", "Acme", Some(salary)).await;

    let november = "/api/cashflow?anchor=2025-12-01";
    assert_eq!(amount(&c.get(november).await["income"]), d("2045"));
    let current = c.get("/api/cashflow").await;
    assert_eq!(amount(&current["income"]), d("2100"), "{current}");
    let detail = c.get(&format!("/api/spending/category/{salary}")).await;
    assert_eq!(amount(&detail["total"]), d("2100"), "{detail}");
    // The row itself keeps the day the bank gave it.
    assert_eq!(detail["transactions"][0]["date"], "2025-12-26");
    let flow = c.get("/api/cashflow/flow").await;
    assert_eq!(amount(&flow["income"]), d("2100"), "{flow}");
    // Over the whole history each cycle has its one salary, and nothing is lost.
    let all = c.get("/api/cashflow?period=ALL").await;
    assert_eq!(amount(&all["income"]), d("4145"), "{all}");
    let buckets: Vec<Decimal> = all["series"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| amount(&b["income"]))
        .collect();
    assert_eq!(buckets, [d("2045"), d("2100")]);

    set(&c, 0).await;
    assert_eq!(amount(&c.get(november).await["income"]), d("4145"));
    assert_eq!(amount(&c.get("/api/cashflow").await["income"]), d("0"));

    // A salary for the next cycle is no money for the days left in this one.
    c.app.clock.set(
        "2026-01-24T10:00:00Z"
            .parse()
            .expect("an instant of the last days of the cycle"),
    );
    // The session of the 15th has expired.
    c.client = c.app.login("alice", "password-1234").await;
    set(&c, 3).await;
    let before = c.get("/api/budget/insights").await["safeToSpend"].clone();
    c.tx(&bank, "2026-01-24", "700", "Acme", Some(salary)).await;
    let after = c.get("/api/budget/insights").await["safeToSpend"].clone();
    assert_eq!(amount(&before["heldBack"]), d("0"));
    assert_eq!(amount(&after["heldBack"]), d("700"), "{after}");
}

#[tokio::test]
async fn an_exceptional_income_leaves_the_savings_rate_and_the_safe_to_spend() {
    let c = ctx().await;
    c.app.create_member("bob", "password-1234").await;
    let bob = c.app.login("bob", "password-1234").await;
    let bank = c.account("Bank", AccountType::Checking).await;
    let livret = c.account("Livret", AccountType::LivretA).await;
    let salary = seeded(&c, "Salaire").await;
    let moves = c.category("Moves", "TRANSFER", None).await;
    c.tx(&bank, "2026-01-02", "2000", "Acme", Some(salary))
        .await;
    let spent = c.tx(&bank, "2026-01-03", "-1500", "Rent", None).await;
    // Set aside before the bonus came: it says nothing about the bonus.
    c.tx(&bank, "2026-01-04", "-100", "Livret", Some(moves))
        .await;
    let bonus = c.tx(&bank, "2026-01-05", "800", "Acme", Some(salary)).await;
    let patch = async |client: &Client, id: i64, body: Value| {
        client
            .patch(&format!("/api/transactions/{id}"))
            .json(&body)
            .send()
            .await
    };

    let flag = json!({"isExceptional": true});
    assert_eq!(patch(&bob, bonus, flag.clone()).await.status, 404);
    assert_eq!(patch(&c.client, spent, flag.clone()).await.status, 400);
    // A change of one field leaves the other alone.
    let shared = patch(&c.client, bonus, json!({"personalSharePercent": 50})).await;
    assert!(shared.json().get("isExceptional").is_none());
    let flagged = patch(&c.client, bonus, flag).await.json();
    assert_eq!(flagged["isExceptional"], true);
    assert_eq!(num(&flagged["personalSharePercent"]), "50");
    let reset = patch(&c.client, bonus, json!({"personalSharePercent": null})).await;
    assert_eq!(reset.json()["isExceptional"], true);
    assert!(reset.json().get("personalSharePercent").is_none());

    let insights = c.get("/api/budget/insights").await;
    let savings = &insights["savings"];
    assert_eq!(amount(&savings["exceptionalIncome"]), d("800"));
    assert_eq!(amount(&savings["liquidSavingsRate"]), d("0.25"));
    let safe = &insights["safeToSpend"];
    assert_eq!(amount(&safe["heldBack"]), d("800"));
    assert_eq!(amount(&safe["safeToSpend"]), d("200"), "{safe}");
    // It stays an income in the cashflow.
    assert_eq!(amount(&c.get("/api/cashflow").await["income"]), d("2800"));

    // What went to savings since is no longer on the checking account to hold back.
    c.tx(&bank, "2026-01-06", "-600", "Livret", Some(moves))
        .await;
    c.tx(&livret, "2026-01-06", "600", "Bank", Some(moves))
        .await;
    let safe = c.get("/api/budget/insights").await["safeToSpend"].clone();
    assert_eq!(amount(&safe["heldBack"]), d("200"), "{safe}");

    let off = patch(&c.client, bonus, json!({"isExceptional": false})).await;
    assert!(off.json().get("isExceptional").is_none());
    let savings = c.get("/api/budget/insights").await["savings"].clone();
    assert_eq!(amount(&savings["exceptionalIncome"]), d("0"));
}

/// The kind and the fingerprint of each listed anomaly.
fn flagged(list: &Value) -> Vec<(String, String)> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|a| {
            (
                a["kind"].as_str().unwrap().to_owned(),
                a["fingerprint"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_charge_taken_twice_is_listed_until_dismissed() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let savings = c.account("Autre", AccountType::Checking).await;
    let transfer = c.category("Virements", "TRANSFER", None).await;
    let first = c
        .tx(&checking, "2026-01-08", "-42.00", "GARAGE", None)
        .await;
    let second = c
        .tx(&checking, "2026-01-11", "-42.05", "Garage", None)
        .await;
    // Four days later, six cents off, the other way, another account, a transfer: no duplicate.
    c.tx(&checking, "2026-01-15", "-42.00", "GARAGE", None)
        .await;
    c.tx(&checking, "2026-01-09", "-42.11", "GARAGE", None)
        .await;
    c.tx(&checking, "2026-01-09", "42.00", "GARAGE", None).await;
    c.tx(&savings, "2026-01-09", "-42.00", "GARAGE", None).await;
    for _ in 0..2 {
        c.tx(&checking, "2026-01-09", "-300", "VIR", Some(transfer))
            .await;
    }
    // Too old to be worth a check.
    for _ in 0..2 {
        c.tx(&checking, "2025-09-09", "-17", "CAFE", None).await;
    }

    let list = c.get("/api/budget/anomalies").await;
    let fingerprint = format!("{first}-{second}");
    assert_eq!(
        flagged(&list),
        [("DUPLICATE".to_owned(), fingerprint.clone())]
    );
    assert_eq!(list[0]["transaction"]["id"], second);
    assert_eq!(list[0]["duplicateOf"]["id"], first);
    assert_eq!(list[0]["duplicateTransaction"]["id"], first);

    // Another member neither sees it nor can dismiss it.
    c.app.create_member("bob", "password-1234").await;
    let bob = c.app.login("bob", "password-1234").await;
    let body = json!({"kind": "DUPLICATE", "fingerprint": fingerprint});
    let path = "/api/budget/anomalies/dismiss";
    assert_eq!(
        bob.get("/api/budget/anomalies").send().await.json(),
        json!([])
    );
    let r = bob.post(path).json(&body).send().await;
    assert_eq!(r.status, 404);
    assert_eq!(r.json()["detail"], "Transaction not found");
    for wrong in [
        json!({"kind": "OUTLIER", "fingerprint": fingerprint}),
        json!({"kind": "DUPLICATE", "fingerprint": format!("{second}-{first}")}),
        json!({"kind": "DUPLICATE", "fingerprint": "x"}),
    ] {
        assert_eq!(c.client.post(path).json(&wrong).send().await.status, 422);
    }

    for _ in 0..2 {
        assert_eq!(c.client.post(path).json(&body).send().await.status, 204);
    }
    assert_eq!(c.get("/api/budget/anomalies").await, json!([]));
}

#[tokio::test]
async fn an_expense_far_above_its_category_is_an_outlier() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let shop = c.category("Magasin", "EXPENSE", None).await;
    let rare = c.category("Rare", "EXPENSE", None).await;
    for (date, amount) in [
        ("2025-03-01", "-40"),
        ("2025-06-01", "-60"),
        ("2025-12-01", "-50"),
    ] {
        c.tx(&checking, date, amount, "SHOP", Some(shop)).await;
    }
    for (date, amount) in [
        ("2025-06-02", "-10"),
        ("2025-12-02", "-12"),
        ("2026-01-02", "-900"),
    ] {
        c.tx(&checking, date, amount, "RARE", Some(rare)).await;
    }
    let big = c
        .tx(&checking, "2026-01-05", "-400", "SHOP", Some(shop))
        .await;

    let list = c.get("/api/budget/anomalies").await;
    assert_eq!(flagged(&list), [("OUTLIER".to_owned(), big.to_string())]);
    assert_eq!(num(&list[0]["categoryMedian"]), "55.00");
    assert!(list[0].get("duplicateOf").is_none());
    assert!(list[0].get("duplicateTransaction").is_none());

    let body = json!({"kind": "OUTLIER", "fingerprint": big.to_string()});
    let r = c.client.post("/api/budget/anomalies/dismiss").json(&body);
    assert_eq!(r.send().await.status, 204);
    assert_eq!(c.get("/api/budget/anomalies").await, json!([]));

    // Under 50 euros nothing is worth a check, however far from the median.
    for (date, amount) in [
        ("2025-10-01", "-3"),
        ("2025-11-01", "-3"),
        ("2025-12-03", "-3"),
        ("2026-01-03", "-49"),
    ] {
        c.tx(&checking, date, amount, "CAFE", Some(rare)).await;
    }
    let left = flagged(&c.get("/api/budget/anomalies").await);
    assert_eq!(left.len(), 1, "{left:?}");
}

#[tokio::test]
async fn duplicate_detection_checks_payment_channel_and_merchant_proximity() {
    let mut c = ctx().await;
    c.app.clock.set(
        chrono::NaiveDate::from_ymd_opt(2026, 12, 5)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap()
            .and_utc(),
    );
    // Refresh the session cookie after advancing the clock by 11 months so the JWT is valid.
    c.client = c.app.login("alice", "password-1234").await;
    let checking = c.account("Courant", AccountType::Checking).await;

    // Production regression: instant transfer to a person vs card payment to Apple on the same day
    // within 0.01 EUR must NEVER be paired as a duplicate.
    c.tx(
        &checking,
        "2026-12-01",
        "-15.00",
        "VIR INST WERO ENZO MODENA",
        None,
    )
    .await;
    let apple_first = c
        .tx(
            &checking,
            "2026-12-01",
            "-14.99",
            "PAIEMENT CB APPLE.COM/BILL",
            None,
        )
        .await;
    // Different merchants on the same card channel and incompatible channels for the same merchant
    // must also be ignored.
    c.tx(
        &checking,
        "2026-12-01",
        "-19.99",
        "PRLV SEPA FREE TELECOM",
        None,
    )
    .await;
    c.tx(
        &checking,
        "2026-12-02",
        "-19.99",
        "PAIEMENT CB 0112 FREE TELECOM",
        None,
    )
    .await;
    c.tx(
        &checking,
        "2026-12-01",
        "-12.50",
        "PAIEMENT CB 0112 PARIS MONOPRIX",
        None,
    )
    .await;
    c.tx(
        &checking,
        "2026-12-01",
        "-12.49",
        "PAIEMENT CB 0112 PARIS FRANPRIX",
        None,
    )
    .await;

    assert_eq!(c.get("/api/budget/anomalies").await, json!([]));

    // A genuine duplicate for the same merchant (even with bank prefix/date/PAYWEB noise and a
    // 0.01 EUR gap) IS detected and exposes both duplicateOf and duplicateTransaction.
    let apple_second = c
        .tx(
            &checking,
            "2026-12-02",
            "-15.00",
            "CARTE XXXX1234 PAYWEB9876 APPLE.COM/BILL",
            None,
        )
        .await;

    let list = c.get("/api/budget/anomalies").await;
    assert_eq!(
        flagged(&list),
        [(
            "DUPLICATE".to_owned(),
            format!("{apple_first}-{apple_second}")
        )]
    );
    assert_eq!(list[0]["transaction"]["id"], apple_second);
    assert_eq!(list[0]["duplicateOf"]["id"], apple_first);
    assert_eq!(list[0]["duplicateTransaction"]["id"], apple_first);
    assert_eq!(
        list[0]["duplicateTransaction"]["description"],
        "PAIEMENT CB APPLE.COM/BILL"
    );
    assert_eq!(list[0]["duplicateTransaction"]["date"], "2026-12-01");
    assert_eq!(list[0]["duplicateTransaction"]["accountName"], "Courant");
}

#[tokio::test]
async fn budget_effective_share_percent_follows_scope_and_override_precedence() {
    let c = ctx().await;
    let (_, bob_id) = c.app.create_member("bob", "password-1234").await;
    let bob_client = c.app.login("bob", "password-1234").await;
    let own = c.account("Own", AccountType::Checking).await;
    let joint = c.account("Compte Joint (CM)", AccountType::Checking).await;
    share_with(&c, &joint, bob_id).await;

    let groceries = c
        .get("/api/categories")
        .await
        .as_array()
        .unwrap()
        .iter()
        .find(|cat| cat["name"] == "Courses")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let bob_groceries = {
        let cats = bob_client.get("/api/categories").send().await.json();
        cats.as_array()
            .unwrap()
            .iter()
            .find(|cat| cat["name"] == "Courses")
            .unwrap()["id"]
            .as_i64()
            .unwrap()
    };

    // Joint account (50% ownership): default, explicit 30%, explicit 100%, explicit 0%.
    let joint_default = c
        .tx(
            &joint,
            "2026-01-05",
            "-90.00",
            "Menage Joint",
            Some(groceries),
        )
        .await;
    let joint_30 = c
        .tx(
            &joint,
            "2026-01-06",
            "-100.00",
            "Joint Explicit 30",
            Some(groceries),
        )
        .await;
    let joint_100 = c
        .tx(
            &joint,
            "2026-01-07",
            "-80.00",
            "Joint Explicit 100",
            Some(groceries),
        )
        .await;
    let joint_0 = c
        .tx(
            &joint,
            "2026-01-08",
            "-60.00",
            "Joint Explicit 0",
            Some(groceries),
        )
        .await;
    // Personal account (100% ownership): default and explicit 40%.
    let own_default = c
        .tx(&own, "2026-01-09", "-50.00", "Own Default", Some(groceries))
        .await;
    let own_40 = c
        .tx(
            &own,
            "2026-01-10",
            "-50.00",
            "Own Explicit 40",
            Some(groceries),
        )
        .await;

    for (tx_id, pct) in [(joint_30, 30), (joint_100, 100), (joint_0, 0), (own_40, 40)] {
        let res = c
            .client
            .patch(&format!("/api/transactions/{tx_id}"))
            .json(&json!({ "personalSharePercent": pct }))
            .send()
            .await;
        assert_eq!(res.status, 200, "{}", res.text());
        let body = res.json();
        if pct < 100 {
            assert_eq!(num(&body["effectiveSharePercent"]), pct.to_string());
        } else {
            assert!(body.get("effectiveSharePercent").is_none(), "{body}");
        }
    }

    let find_tx = |rows: &Value, id: i64| -> Value {
        rows.as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("missing tx {id} in {rows}"))
    };

    // 1. Category detail in scope=me:
    //    total = -45 (joint 50%) - 30 (joint 30%) - 80 (joint 100%) - 0 (joint 0%) - 50 (own 100%) - 20 (own 40%) = -225.
    let detail_me = c
        .get(&format!("/api/spending/category/{groceries}?scope=me"))
        .await;
    assert_eq!(d(&num(&detail_me["total"])).normalize(), d("-225"));
    let txs_me = &detail_me["transactions"];
    assert_eq!(
        num(&find_tx(txs_me, joint_default)["effectiveSharePercent"]),
        "50"
    );
    assert!(
        find_tx(txs_me, joint_default)
            .get("personalSharePercent")
            .is_none()
    );
    assert_eq!(
        num(&find_tx(txs_me, joint_30)["effectiveSharePercent"]),
        "30"
    );
    assert!(
        find_tx(txs_me, joint_100)
            .get("effectiveSharePercent")
            .is_none()
    );
    assert_eq!(num(&find_tx(txs_me, joint_0)["effectiveSharePercent"]), "0");
    assert!(
        find_tx(txs_me, own_default)
            .get("effectiveSharePercent")
            .is_none()
    );
    assert_eq!(num(&find_tx(txs_me, own_40)["effectiveSharePercent"]), "40");

    // 2. Category detail in scope=joint: only joint account, every row at 100% (effectiveSharePercent omitted).
    //    total = -90 - 100 - 80 - 60 = -330.
    let detail_joint = c
        .get(&format!("/api/spending/category/{groceries}?scope=joint"))
        .await;
    assert_eq!(d(&num(&detail_joint["total"])).normalize(), d("-330"));
    let txs_joint = detail_joint["transactions"].as_array().unwrap();
    assert_eq!(txs_joint.len(), 4);
    for row in txs_joint {
        assert!(
            row.get("effectiveSharePercent").is_none(),
            "joint scope must not weight rows: {row}"
        );
    }

    // 3. Category detail in scope=household: all accounts, every row at 100% (effectiveSharePercent omitted).
    //    total = -330 - 50 - 50 = -430.
    let detail_household = c
        .get(&format!(
            "/api/spending/category/{groceries}?scope=household"
        ))
        .await;
    assert_eq!(d(&num(&detail_household["total"])).normalize(), d("-430"));
    for row in detail_household["transactions"].as_array().unwrap() {
        assert!(
            row.get("effectiveSharePercent").is_none(),
            "household scope must not weight rows: {row}"
        );
    }

    // 4. Cross-account /api/transactions search also exposes effectiveSharePercent in Me semantics.
    let search = c
        .get("/api/transactions?from=2026-01-01&to=2026-01-31")
        .await;
    assert_eq!(
        num(&find_tx(&search, joint_default)["effectiveSharePercent"]),
        "50"
    );
    assert_eq!(
        num(&find_tx(&search, joint_30)["effectiveSharePercent"]),
        "30"
    );
    assert!(
        find_tx(&search, joint_100)
            .get("effectiveSharePercent")
            .is_none()
    );
    assert!(
        find_tx(&search, own_default)
            .get("effectiveSharePercent")
            .is_none()
    );
    assert_eq!(
        num(&find_tx(&search, own_40)["effectiveSharePercent"]),
        "40"
    );

    // 5. Resetting personalSharePercent to null on a 50% joint account restores effectiveSharePercent = 50.
    let reset = c
        .client
        .patch(&format!("/api/transactions/{joint_100}"))
        .json(&json!({ "personalSharePercent": null }))
        .send()
        .await;
    assert_eq!(reset.status, 200, "{}", reset.text());
    let reset_body = reset.json();
    assert!(reset_body.get("personalSharePercent").is_none());
    assert_eq!(num(&reset_body["effectiveSharePercent"]), "50");

    // 6. Co-owner (Bob) sees effectiveSharePercent = 50 in scope=me, omitted in scope=joint,
    //    and never sees Alice's personal transactions in /api/transactions.
    let bob_me = bob_client
        .get(&format!("/api/spending/category/{bob_groceries}?scope=me"))
        .send()
        .await
        .json();
    assert_eq!(
        num(&find_tx(&bob_me["transactions"], joint_default)["effectiveSharePercent"]),
        "50"
    );
    let bob_joint = bob_client
        .get(&format!(
            "/api/spending/category/{bob_groceries}?scope=joint"
        ))
        .send()
        .await
        .json();
    assert!(
        find_tx(&bob_joint["transactions"], joint_default)
            .get("effectiveSharePercent")
            .is_none()
    );
    let bob_search = bob_client
        .get("/api/transactions?from=2026-01-01&to=2026-01-31")
        .send()
        .await
        .json();
    assert_eq!(bob_search, json!([]));
}

#[tokio::test]
async fn tricount_co_payer_rows_expose_shared_origin_without_redividing_totals() {
    let c = ctx().await;
    let (_, bob_id) = c.app.create_member("bob", "password-1234").await;
    let bob_client = c.app.login("bob", "password-1234").await;

    let cats = c.get("/api/categories").await;
    let category_id = |name: &str| {
        cats.as_array()
            .unwrap()
            .iter()
            .find(|cat| cat["name"] == name)
            .unwrap()["id"]
            .as_i64()
            .unwrap()
    };
    let logement = category_id("Logement");
    let courses = category_id("Courses");

    // Virtual Tricount co-payer budget account (100% owned by Alice, excluded from net worth).
    let tricount_acct = c.account("Tricount Maison", AccountType::Checking).await;
    picsou::db::query("UPDATE account SET exclude_from_net_worth = true WHERE id = $1")
        .bind(tricount_acct.id)
        .execute(&c.app.state.db)
        .await
        .unwrap();

    // 1. 200 EUR total / 100 EUR self share (50%) -> tx.amount is ALREADY -100.00.
    let tx_ramonage = c
        .tx(
            &tricount_acct,
            "2026-01-10",
            "-100.00",
            "Ramonage Poele (Tricount — Conjoint)",
            Some(logement),
        )
        .await;
    // 2. 150 EUR total / 50 EUR self share (33.33%).
    let tx_uneven = c
        .tx(
            &tricount_acct,
            "2026-01-11",
            "-50.00",
            "Bricolage (Tricount — Conjoint)",
            Some(courses),
        )
        .await;
    // 3. 80 EUR total / 80 EUR self share (100% for Alice) -> shared fields must be omitted.
    let tx_full = c
        .tx(
            &tricount_acct,
            "2026-01-12",
            "-80.00",
            "Achat 100% perso (Tricount — Conjoint)",
            Some(courses),
        )
        .await;
    // 4. Co-payer INCOME: 80 EUR total / 40 EUR self share (50%) -> positive sharedTotalAmount.
    let tx_income = c
        .tx(
            &tricount_acct,
            "2026-01-13",
            "40.00",
            "Remboursement EDF (Tricount — Conjoint)",
            Some(courses),
        )
        .await;

    let conn_id: i64 = picsou::db::query_scalar(
        "INSERT INTO tricount_connection (member_id, public_key, title, self_alias, budget_account_id) \
         VALUES ($1, 'co-payer-origin-key', 'Maison', 'Alice', $2) RETURNING id",
    )
    .bind(c.member)
    .bind(tricount_acct.id)
    .fetch_one(&c.app.state.db)
    .await
    .unwrap();

    struct CoPayerSeed<'a> {
        uuid: &'a str,
        date: &'a str,
        kind: &'a str,
        desc: &'a str,
        total: &'a str,
        self_share: &'a str,
        other_share: &'a str,
        tx_id: i64,
    }
    let entries = [
        CoPayerSeed {
            uuid: "cp-ramonage",
            date: "2026-01-10",
            kind: "NORMAL",
            desc: "Ramonage Poele",
            total: "200.00",
            self_share: "100.00",
            other_share: "100.00",
            tx_id: tx_ramonage,
        },
        CoPayerSeed {
            uuid: "cp-uneven",
            date: "2026-01-11",
            kind: "NORMAL",
            desc: "Bricolage",
            total: "150.00",
            self_share: "50.00",
            other_share: "100.00",
            tx_id: tx_uneven,
        },
        CoPayerSeed {
            uuid: "cp-full",
            date: "2026-01-12",
            kind: "NORMAL",
            desc: "Achat 100% perso",
            total: "80.00",
            self_share: "80.00",
            other_share: "0.00",
            tx_id: tx_full,
        },
        CoPayerSeed {
            uuid: "cp-income",
            date: "2026-01-13",
            kind: "INCOME",
            desc: "Remboursement EDF",
            total: "80.00",
            self_share: "40.00",
            other_share: "40.00",
            tx_id: tx_income,
        },
    ];
    for entry in entries {
        picsou::db::query(
            "INSERT INTO tricount_entry (connection_id, external_uuid, entry_date, entry_type, \
             description, payer_name, total_amount, currency, self_share, other_share, \
             match_status, matched_transaction_id) \
             VALUES ($1, $2, $3, $4, $5, 'Conjoint', $6, 'EUR', $7, $8, 'IMPORTED_CO_PAYER', $9)",
        )
        .bind(conn_id)
        .bind(entry.uuid)
        .bind(chrono::NaiveDate::parse_from_str(entry.date, "%Y-%m-%d").unwrap())
        .bind(entry.kind)
        .bind(entry.desc)
        .bind(d(entry.total))
        .bind(d(entry.self_share))
        .bind(d(entry.other_share))
        .bind(entry.tx_id)
        .execute(&c.app.state.db)
        .await
        .unwrap();
    }

    let find_tx = |rows: &Value, id: i64| -> Value {
        rows.as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("missing tx {id} in {rows}"))
    };

    // 1. GET /api/spending/category/{logement}?scope=me:
    //    CRITICAL GUARDRAIL: spent total stays -100.00 (never -50.00), amount stays -100.00,
    //    effectiveSharePercent is absent, sharedTotalAmount = -200.00 and sharedSharePercent = 50.
    let detail_me = c
        .get(&format!("/api/spending/category/{logement}?scope=me"))
        .await;
    assert_eq!(d(&num(&detail_me["total"])).normalize(), d("-100"));
    let ramonage_me = find_tx(&detail_me["transactions"], tx_ramonage);
    assert_eq!(d(&num(&ramonage_me["amount"])).normalize(), d("-100"));
    assert!(
        ramonage_me.get("effectiveSharePercent").is_none(),
        "{ramonage_me}"
    );
    assert_eq!(
        d(&num(&ramonage_me["sharedTotalAmount"])).normalize(),
        d("-200")
    );
    assert_eq!(num(&ramonage_me["sharedSharePercent"]), "50");

    // 2. GET /api/spending/category/{courses}?scope=me:
    //    total = -50 - 80 + 40 = -90 (never re-divided).
    let courses_me = c
        .get(&format!("/api/spending/category/{courses}?scope=me"))
        .await;
    assert_eq!(d(&num(&courses_me["total"])).normalize(), d("-90"));
    let uneven_me = find_tx(&courses_me["transactions"], tx_uneven);
    assert_eq!(d(&num(&uneven_me["amount"])).normalize(), d("-50"));
    assert_eq!(
        d(&num(&uneven_me["sharedTotalAmount"])).normalize(),
        d("-150")
    );
    assert_eq!(num(&uneven_me["sharedSharePercent"]), "33.33");

    let full_me = find_tx(&courses_me["transactions"], tx_full);
    assert_eq!(d(&num(&full_me["amount"])).normalize(), d("-80"));
    assert!(full_me.get("sharedTotalAmount").is_none(), "{full_me}");
    assert!(full_me.get("sharedSharePercent").is_none(), "{full_me}");

    let income_me = find_tx(&courses_me["transactions"], tx_income);
    assert_eq!(d(&num(&income_me["amount"])).normalize(), d("40"));
    assert_eq!(
        d(&num(&income_me["sharedTotalAmount"])).normalize(),
        d("80")
    );
    assert_eq!(num(&income_me["sharedSharePercent"]), "50");

    // 3. Outside scope=me (joint & household): sharedTotalAmount / sharedSharePercent omitted,
    //    while total reflects the full co-payer total (-200.00).
    for scope in ["joint", "household"] {
        let detail = c
            .get(&format!("/api/spending/category/{logement}?scope={scope}"))
            .await;
        assert_eq!(d(&num(&detail["total"])).normalize(), d("-200"));
        let row = find_tx(&detail["transactions"], tx_ramonage);
        assert!(row.get("sharedTotalAmount").is_none(), "{scope}: {row}");
        assert!(row.get("sharedSharePercent").is_none(), "{scope}: {row}");
        assert!(row.get("effectiveSharePercent").is_none(), "{scope}: {row}");
    }

    // 4. GET /api/transactions also exposes sharedTotalAmount & sharedSharePercent.
    let search = c
        .get("/api/transactions?from=2026-01-01&to=2026-01-31")
        .await;
    let ramonage_search = find_tx(&search, tx_ramonage);
    assert_eq!(d(&num(&ramonage_search["amount"])).normalize(), d("-100"));
    assert!(ramonage_search.get("effectiveSharePercent").is_none());
    assert_eq!(
        d(&num(&ramonage_search["sharedTotalAmount"])).normalize(),
        d("-200")
    );
    assert_eq!(num(&ramonage_search["sharedSharePercent"]), "50");
    assert!(find_tx(&search, tx_full).get("sharedTotalAmount").is_none());

    // 5. PATCH /api/transactions/{id} preserves shared origin when personalSharePercent is null,
    //    and yields to effectiveSharePercent if the member explicitly sets a partial override.
    let patched_null = c
        .client
        .patch(&format!("/api/transactions/{tx_ramonage}"))
        .json(&json!({ "personalSharePercent": null }))
        .send()
        .await;
    assert_eq!(patched_null.status, 200, "{}", patched_null.text());
    let patched_null_body = patched_null.json();
    assert_eq!(
        d(&num(&patched_null_body["sharedTotalAmount"])).normalize(),
        d("-200")
    );
    assert_eq!(num(&patched_null_body["sharedSharePercent"]), "50");
    assert!(patched_null_body.get("effectiveSharePercent").is_none());

    let patched_50 = c
        .client
        .patch(&format!("/api/transactions/{tx_ramonage}"))
        .json(&json!({ "personalSharePercent": 50 }))
        .send()
        .await;
    assert_eq!(patched_50.status, 200, "{}", patched_50.text());
    let patched_50_body = patched_50.json();
    assert_eq!(num(&patched_50_body["effectiveSharePercent"]), "50");
    assert!(patched_50_body.get("sharedTotalAmount").is_none());
    assert!(patched_50_body.get("sharedSharePercent").is_none());

    let restored = c
        .client
        .patch(&format!("/api/transactions/{tx_ramonage}"))
        .json(&json!({ "personalSharePercent": null }))
        .send()
        .await;
    assert_eq!(restored.status, 200, "{}", restored.text());
    let restored_body = restored.json();
    assert_eq!(
        d(&num(&restored_body["sharedTotalAmount"])).normalize(),
        d("-200")
    );
    assert_eq!(num(&restored_body["sharedSharePercent"]), "50");

    // 6. Member isolation: Bob cannot read Alice's Tricount co-payer rows.
    let _ = bob_id;
    let bob_search = bob_client
        .get("/api/transactions?from=2026-01-01&to=2026-01-31")
        .send()
        .await
        .json();
    assert_eq!(bob_search, json!([]));
}
