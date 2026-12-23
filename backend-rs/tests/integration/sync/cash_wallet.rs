//! The « Liquide » cash wallet, through the API with a wiremocked Tricount.

use chrono::{DateTime, Utc};
use picsou::db;
use picsou::ledger::accounts::{self, NewAccount};
use picsou::ledger::model::{AccountType, NewTransaction};
use picsou::ledger::transactions;
use picsou::testing::{Client, TestApp};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use wiremock::MockServer;

use super::tricount::{
    d, day, epoch, insert_bank_account, mount_tricount_mocks, num, registry_of, shared_entry,
};

const KEY: &str = "SyntheticKey12345";

/// An entry Alice paid and shares by half with Partner.
fn paid(uuid: &str, date: &str, total: &str, half: &str) -> Value {
    shared_entry(
        [uuid, "NORMAL", "Alice", date],
        &format!("-{total}"),
        [&format!("-{half}"), &format!("-{half}")],
    )
}

fn entries() -> Vec<Value> {
    vec![
        paid("painting", "2025-10-06", "40.00", "20.00"),
        paid("first", "2025-11-05", "30.00", "15.00"),
        paid("second", "2025-11-06", "12.00", "6.00"),
        shared_entry(
            ["sale", "INCOME", "Alice", "2025-11-20"],
            "50.00",
            ["25.00", "25.00"],
        ),
        paid("climbing", "2025-12-12", "87.50", "43.75"),
    ]
}

struct Home {
    app: TestApp,
    server: MockServer,
    alice: Client,
    alice_id: i64,
    connection: i64,
    bank: Vec<i64>,
}

const WITHDRAWAL_1: (&str, &str, &str) = (
    "2025-11-03",
    "RETRAIT DAB 0504 VILLE BANQUE CARTE 0112",
    "-300.00",
);
const WITHDRAWAL_2: (&str, &str, &str) = ("2025-12-10", "Retrait carte : NOM", "-200.00");

impl Home {
    async fn new(entries: Vec<Value>, rows: &[(&str, &str, &str)]) -> Self {
        let server = MockServer::start().await;
        mount_tricount_mocks(&server, registry_of(entries)).await;
        let app = TestApp::builder()
            .env("TRICOUNT_API_URL", server.uri())
            .with_admin()
            .spawn()
            .await;
        app.clock.set(epoch());
        let (_, alice_id) = app.create_member("alice", "password-1234").await;
        let alice = app.login("alice", "password-1234").await;
        let bank = insert_bank_account(&app, alice_id, rows).await;
        let mut home = Self {
            app,
            server,
            alice,
            alice_id,
            connection: 0,
            bank,
        };
        home.connect().await;
        home
    }

    async fn connect(&mut self) {
        let created = self
            .alice
            .post("/api/tricount/connections")
            .json(&json!({ "urlOrKey": KEY, "selfAlias": "Alice" }))
            .send()
            .await;
        assert_eq!(created.status, 201, "{}", created.text());
        self.connection = created.json()["connection"]["id"].as_i64().unwrap();
    }

    async fn registry(&self, entries: Vec<Value>) {
        self.server.reset().await;
        mount_tricount_mocks(&self.server, registry_of(entries)).await;
        self.sync().await;
    }

    async fn sync(&self) {
        let path = format!("/api/tricount/connections/{}/sync", self.connection);
        let done = self.alice.post(&path).send().await;
        assert_eq!(done.status, 200, "{}", done.text());
    }

    async fn entry(&self, description: &str) -> Value {
        let path = format!("/api/tricount/connections/{}/entries", self.connection);
        let list = self.alice.get(&path).send().await.json();
        list["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["description"] == description)
            .cloned()
            .unwrap_or_else(|| panic!("no entry {description}"))
    }

    async fn entry_id(&self, description: &str) -> i64 {
        self.entry(description).await["id"].as_i64().unwrap()
    }

    async fn post(&self, path: &str, body: Value) -> u16 {
        self.alice
            .post(path)
            .json(&body)
            .send()
            .await
            .status
            .as_u16()
    }

    async fn link(&self, description: &str, tx: i64) -> u16 {
        let path = format!(
            "/api/tricount/entries/{}/match",
            self.entry_id(description).await
        );
        self.post(&path, json!({ "transactionIds": [tx] })).await
    }

    async fn cash(&self, description: &str) -> u16 {
        let path = format!(
            "/api/tricount/entries/{}/cash",
            self.entry_id(description).await
        );
        self.post(&path, json!({})).await
    }

    async fn unlink(&self, description: &str) {
        let path = format!(
            "/api/tricount/entries/{}/unlink",
            self.entry_id(description).await
        );
        assert_eq!(self.post(&path, json!({})).await, 204);
    }

    async fn activate(&self) {
        assert_eq!(self.post("/api/cash-wallet", json!({})).await, 201);
    }

    async fn wallet(&self) -> i64 {
        db::query_scalar(
            "SELECT id FROM account WHERE member_id = $1 AND external_account_id LIKE 'picsou:cash:%'",
        )
        .bind(self.alice_id)
        .fetch_one(&self.app.state.db)
        .await
        .unwrap()
    }

    async fn balance(&self) -> Decimal {
        let path = format!("/api/accounts/{}", self.wallet().await);
        let account = self.alice.get(&path).send().await.json();
        d(&num(&account["currentBalance"]))
    }

    /// (row id, external id, amount) of the wallet, by id.
    async fn rows(&self) -> Vec<(i64, String, Decimal)> {
        let wallet = self.wallet().await;
        let mut rows: Vec<(i64, String, Decimal)> =
            transactions::find_by_account_newest_first(&self.app.state.db, wallet)
                .await
                .unwrap()
                .into_iter()
                .map(|t| (t.id, t.external_id.unwrap_or_default(), t.amount))
                .collect();
        rows.sort_by_key(|r| r.0);
        rows
    }

    /// The amounts of the wallet's rows of a kind (`atm`, `tri`, `rest`, `pocket`, `count`).
    async fn amounts(&self, kind: &str) -> Vec<Decimal> {
        let prefix = format!("{kind}:");
        let mut amounts: Vec<Decimal> = self
            .rows()
            .await
            .into_iter()
            .filter(|r| r.1.starts_with(&prefix))
            .map(|r| r.2)
            .collect();
        amounts.sort_unstable();
        amounts
    }

    /// (income, expense, transferred in, transferred out) of a range.
    async fn figures(&self, from: &str, to: &str, off_net_worth: bool) -> Vec<Decimal> {
        let path =
            format!("/api/cashflow/flow?from={from}&to={to}&include_off_net_worth={off_net_worth}");
        let flow = self.alice.get(&path).send().await;
        assert_eq!(flow.status, 200, "{}", flow.text());
        let flow = flow.json();
        ["income", "expense", "transferredIn", "transferredOut"]
            .iter()
            .map(|k| d(&num(&flow[*k])).normalize())
            .collect()
    }

    async fn months(&self) -> Vec<Vec<Decimal>> {
        let mut out = Vec::new();
        for (from, to) in [
            ("2025-10-01", "2025-10-31"),
            ("2025-11-01", "2025-11-30"),
            ("2025-12-01", "2025-12-31"),
        ] {
            out.push(self.figures(from, to, true).await);
        }
        out
    }

    async fn category(&self, tx: i64) -> Option<i64> {
        db::query_scalar("SELECT category_id FROM \"transaction\" WHERE id = $1")
            .bind(tx)
            .fetch_one(&self.app.state.db)
            .await
            .unwrap()
    }

    async fn category_of(&self, slug: &str) -> i64 {
        // Listing them seeds the defaults.
        self.alice.get("/api/categories").send().await;
        db::query_scalar("SELECT id FROM category WHERE member_id = $1 AND slug = $2")
            .bind(self.alice_id)
            .bind(slug)
            .fetch_one(&self.app.state.db)
            .await
            .unwrap()
    }

    async fn categorize(&self, tx: i64, category: i64) {
        let done = self
            .alice
            .put(&format!("/api/transactions/{tx}/category"))
            .json(&json!({ "categoryId": category }))
            .send()
            .await;
        assert_eq!(done.status, 204, "{}", done.text());
    }

    async fn bank_row(&self, date: &str, label: &str, amount: &str) -> i64 {
        let account: i64 = db::query_scalar("SELECT account_id FROM \"transaction\" WHERE id = $1")
            .bind(self.bank[0])
            .fetch_one(&self.app.state.db)
            .await
            .unwrap();
        let tx = NewTransaction::new(account, day(date), label, d(amount));
        transactions::insert(&self.app.state.db, &tx, epoch())
            .await
            .unwrap()
            .id
    }
}

fn amounts(of: &[&str]) -> Vec<Decimal> {
    of.iter().map(|a| d(a)).collect()
}

fn later(date: &str) -> DateTime<Utc> {
    day(date).and_hms_opt(12, 0, 0).unwrap().and_utc()
}

#[tokio::test]
async fn activation_empties_the_past_without_changing_the_budget() {
    let home = Home::new(
        entries(),
        &[
            WITHDRAWAL_1,
            WITHDRAWAL_2,
            ("2025-12-02", "VIR RETRAIT LIVRET", "-50.00"),
            ("2025-12-03", "FRAIS RETRAIT DAB", "-2.00"),
            ("2025-12-04", "RETRAIT DAB 0504 JOINT", "-80.00"),
        ],
    )
    .await;
    // The last withdrawal moves to an account shared by half: it stays a shared expense.
    let (_, bob_id) = home.app.create_member("bob", "password-1234").await;
    let joint = NewAccount::new(home.alice_id, "Joint", AccountType::Checking);
    let joint = accounts::insert(&home.app.state.db, &joint, epoch())
        .await
        .unwrap()
        .id;
    db::query("UPDATE \"transaction\" SET account_id = $2 WHERE id = $1")
        .bind(home.bank[4])
        .bind(joint)
        .execute(&home.app.state.db)
        .await
        .unwrap();
    for member_id in [home.alice_id, bob_id] {
        db::query(
            "INSERT INTO account_ownership (account_id, member_id, share_percent, created_at, \
             updated_at) VALUES ($1, $2, 50, $3, $3)",
        )
        .bind(joint)
        .bind(member_id)
        .bind(epoch())
        .execute(&home.app.state.db)
        .await
        .unwrap();
    }
    // A category chosen by hand on a past withdrawal goes to the line that stands for it.
    let gifts = home.category_of("restaurants").await;
    home.categorize(home.bank[0], gifts).await;
    assert_eq!(home.link("climbing", home.bank[1]).await, 204);

    let before = home.months().await;
    home.activate().await;
    assert_eq!(home.months().await, before);
    assert_eq!(home.balance().await, Decimal::ZERO);
    assert_eq!(home.amounts("atm").await, amounts(&["200", "300"]));
    assert_eq!(home.amounts("rest").await, amounts(&["-300", "-112.50"]));
    assert_eq!(home.amounts("tri").await, amounts(&["-87.50"]));
    assert!(home.amounts("pocket").await.is_empty());
    let rest = home.rows().await;
    let rest = rest
        .iter()
        .find(|r| r.1.starts_with("rest:") && r.2 == d("-300"))
        .unwrap()
        .0;
    assert_eq!(home.category(rest).await, Some(gifts));
    let entry = home.entry("climbing").await;
    let linked = entry["matchedTransactions"].as_array().unwrap();
    assert_eq!(linked.len(), 1);
    assert_eq!(
        linked[0]["accountId"].as_i64().unwrap(),
        home.wallet().await
    );
    assert_eq!(d(&num(&linked[0]["personalSharePercent"])), d("50"));

    // The wallet counts whatever the net worth switch says.
    assert_eq!(
        home.figures("2025-11-01", "2025-11-30", false).await,
        before[1]
    );

    // Run again, nothing moves.
    let rows = home.rows().await;
    home.sync().await;
    assert_eq!(home.rows().await, rows);
    assert_eq!(home.post("/api/cash-wallet", json!({})).await, 409);

    // Someone else neither sees it nor counts it.
    let bob = home.app.login("bob", "password-1234").await;
    let wallet = home.wallet().await;
    let seen = bob.get(&format!("/api/accounts/{wallet}")).send().await;
    assert_eq!(seen.status, 404);
    let counted = bob
        .post("/api/cash-wallet/count")
        .json(&json!({ "amount": 5 }))
        .send()
        .await;
    assert_eq!(counted.status, 409);
    let deleted = home
        .alice
        .delete(&format!("/api/accounts/{wallet}"))
        .send()
        .await;
    assert_eq!(deleted.status, 409, "{}", deleted.text());
}

#[tokio::test]
async fn old_cash_expenses_are_taken_out_of_the_unexplained_lines() {
    let home = Home::new(entries(), &[WITHDRAWAL_1]).await;
    assert_eq!(home.cash("first").await, 409);
    home.activate().await;
    assert_eq!(home.amounts("rest").await, amounts(&["-300"]));

    assert_eq!(home.cash("first").await, 204);
    assert_eq!(home.cash("first").await, 204, "twice is once");
    assert_eq!(home.cash("second").await, 204);
    assert_eq!(home.amounts("tri").await, amounts(&["-30", "-12"]));
    assert_eq!(home.amounts("rest").await, amounts(&["-258"]));
    assert_eq!(home.balance().await, Decimal::ZERO);
    // The share of the expense replaces the whole of the withdrawal.
    assert_eq!(
        home.figures("2025-11-01", "2025-11-30", true).await[1],
        d("279")
    );

    home.unlink("first").await;
    home.unlink("second").await;
    assert_eq!(home.amounts("rest").await, amounts(&["-300"]));
    assert!(home.amounts("tri").await.is_empty());

    // Before any withdrawal: the money was already in the pocket, and it is no income.
    assert_eq!(home.cash("painting").await, 204);
    assert_eq!(home.amounts("pocket").await, amounts(&["40"]));
    assert_eq!(home.amounts("rest").await, amounts(&["-300"]));
    let october = home.figures("2025-10-01", "2025-10-31", true).await;
    assert_eq!((october[0], october[1]), (Decimal::ZERO, d("20")));

    // Cash received comes in, and is spent like the rest.
    assert_eq!(home.cash("sale").await, 204);
    assert_eq!(home.amounts("tri").await, amounts(&["-40", "50"]));
    assert_eq!(home.amounts("rest").await, amounts(&["-300", "-50"]));
    assert_eq!(home.balance().await, Decimal::ZERO);

    // A line typed on the account draws the same way, and gives back when deleted.
    let wallet = home.wallet().await;
    let typed = home
        .alice
        .post(&format!("/api/accounts/{wallet}/transactions"))
        .json(&json!({ "date": "2025-11-10", "description": "Marché", "amount": -25 }))
        .send()
        .await;
    assert_eq!(typed.status, 201, "{}", typed.text());
    assert_eq!(home.amounts("rest").await, amounts(&["-275", "-50"]));
    let id = typed.json()["id"].as_i64().unwrap();
    let deleted = home
        .alice
        .delete(&format!("/api/accounts/{wallet}/transactions/{id}"))
        .send()
        .await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    assert_eq!(home.amounts("rest").await, amounts(&["-300", "-50"]));

    // A converted withdrawal is not linked by hand any more.
    assert_eq!(home.link("climbing", home.bank[0]).await, 400);

    // Deleted then restored, the bank account takes its withdrawals out and back.
    let bank: i64 = db::query_scalar("SELECT account_id FROM \"transaction\" WHERE id = $1")
        .bind(home.bank[0])
        .fetch_one(&home.app.state.db)
        .await
        .unwrap();
    let deleted = home
        .alice
        .delete(&format!("/api/accounts/{bank}"))
        .send()
        .await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    assert!(home.amounts("atm").await.is_empty());
    let restored = home
        .alice
        .post(&format!("/api/accounts/{bank}/restore"))
        .send()
        .await;
    assert_eq!(restored.status, 200, "{}", restored.text());
    assert_eq!(home.amounts("atm").await, amounts(&["300"]));
    assert_eq!(home.amounts("rest").await, amounts(&["-300", "-50"]));
}

#[tokio::test]
async fn after_activation_the_wallet_keeps_its_cash_and_follows_the_tricount() {
    let mut home = Home::new(entries(), &[WITHDRAWAL_1]).await;
    home.activate().await;
    home.app.clock.set(later("2026-01-20"));
    // The session opened on the activation day has expired.
    home.alice = home.app.login("alice", "password-1234").await;
    let withdrawal = home
        .bank_row("2026-01-18", "Retrait carte : NOM", "-100.00")
        .await;
    let mut entries = entries();
    entries.push(paid("dinner", "2026-01-19", "20.00", "10.00"));
    home.registry(entries.clone()).await;
    assert_eq!(home.balance().await, d("100"));
    assert_eq!(home.amounts("rest").await, amounts(&["-300"]));

    assert_eq!(home.cash("dinner").await, 204);
    assert_eq!(home.balance().await, d("80"));

    // « Il me reste » writes one line for the difference.
    let count =
        |amount: &'static str| home.post("/api/cash-wallet/count", json!({ "amount": d(amount) }));
    assert_eq!(count("50").await, 204);
    assert_eq!(home.amounts("count").await, amounts(&["-30"]));
    assert_eq!(home.balance().await, d("50"));
    // Counted again the same day: the first line is replaced.
    assert_eq!(count("60").await, 204);
    assert_eq!(home.amounts("count").await, amounts(&["-20"]));
    assert_eq!(count("60").await, 204);
    assert_eq!(home.amounts("count").await, amounts(&["-20"]));
    assert_eq!(home.balance().await, d("60"));
    assert_eq!(count("-1").await, 422);

    // The outflow follows the expense: its amount, then its removal.
    let mut edited = entries.clone();
    *edited.last_mut().unwrap() = paid("dinner", "2026-01-19", "26.00", "13.00");
    home.registry(edited.clone()).await;
    assert_eq!(home.amounts("tri").await, amounts(&["-26"]));
    *edited.last_mut().unwrap() = shared_entry(
        ["dinner", "NORMAL", "Partner", "2026-01-19"],
        "-26.00",
        ["-13.00", "-13.00"],
    );
    home.registry(edited.clone()).await;
    assert!(home.amounts("tri").await.is_empty());
    home.registry(entries.clone()).await;
    assert_eq!(home.cash("dinner").await, 204);
    edited.pop();
    home.registry(edited).await;
    assert!(home.amounts("tri").await.is_empty());

    // Given an expense category by hand, a withdrawal leaves the wallet.
    let category = home.category_of("restaurants").await;
    home.categorize(withdrawal, category).await;
    assert_eq!(home.amounts("atm").await, amounts(&["300"]));
    home.sync().await;
    assert_eq!(home.amounts("atm").await, amounts(&["300"]));
    assert_eq!(home.category(withdrawal).await, Some(category));
}

#[tokio::test]
async fn a_linked_expense_of_another_month_moves_the_share_and_keeps_the_total() {
    let home = Home::new(
        vec![paid("late", "2025-12-02", "20.00", "10.00")],
        &[("2025-11-28", "RETRAIT DAB 0504", "-20.00")],
    )
    .await;
    assert_eq!(home.link("late", home.bank[0]).await, 204);
    let expense = |months: Vec<Vec<Decimal>>| (months[1][1], months[2][1]);
    assert_eq!(expense(home.months().await), (d("10"), Decimal::ZERO));
    home.activate().await;
    assert_eq!(expense(home.months().await), (Decimal::ZERO, d("10")));
    assert_eq!(home.balance().await, Decimal::ZERO);
}

#[tokio::test]
async fn the_cash_stays_spent_when_the_connection_goes_and_comes_back() {
    let mut home = Home::new(entries(), &[WITHDRAWAL_1]).await;
    home.activate().await;
    assert_eq!(home.cash("first").await, 204);
    let removed = home
        .alice
        .delete(&format!("/api/tricount/connections/{}", home.connection))
        .send()
        .await;
    assert_eq!(removed.status, 204, "{}", removed.text());
    assert_eq!(home.amounts("tri").await, amounts(&["-30"]));
    home.connect().await;
    assert_eq!(home.amounts("tri").await, amounts(&["-30"]));
    let entry = home.entry("first").await;
    assert_eq!(entry["matchStatus"], "MATCHED_MANUAL");
    assert_eq!(home.cash("first").await, 204);
    assert_eq!(home.amounts("rest").await, amounts(&["-270"]));
}

#[tokio::test]
async fn a_withdrawal_in_the_wallet_leaves_the_transfers_of_the_same_amount_alone() {
    let home = Home::new(
        entries(),
        &[WITHDRAWAL_1, ("2025-11-04", "VIR LIVRET", "-300.00")],
    )
    .await;
    home.activate().await;
    let savings = NewAccount::new(home.alice_id, "Livret", AccountType::Savings);
    let savings = accounts::insert(&home.app.state.db, &savings, epoch())
        .await
        .unwrap()
        .id;
    let credit = NewTransaction::new(savings, day("2025-11-04"), "VIR LIVRET", d("300.00"));
    let credit = transactions::insert(&home.app.state.db, &credit, epoch())
        .await
        .unwrap()
        .id;
    picsou::ledger::transfers::pair_recent(
        &home.app.state.db,
        home.alice_id,
        day("2026-01-15"),
        epoch(),
    )
    .await
    .unwrap();
    let transfer = home.category_of("virement-interne").await;
    assert_eq!(home.category(home.bank[1]).await, Some(transfer));
    assert_eq!(home.category(credit).await, Some(transfer));
}

/// The expense of each month, and its income: what the budget says.
fn budget(months: Vec<Vec<Decimal>>) -> Vec<(Decimal, Decimal)> {
    months.into_iter().map(|m| (m[0], m[1])).collect()
}

impl Home {
    async fn sql(&self, query: &str, id: i64) {
        db::query(query)
            .bind(id)
            .execute(&self.app.state.db)
            .await
            .unwrap();
    }

    async fn account_of(&self, tx: i64) -> i64 {
        db::query_scalar("SELECT account_id FROM \"transaction\" WHERE id = $1")
            .bind(tx)
            .fetch_one(&self.app.state.db)
            .await
            .unwrap()
    }

    /// Another account of Alice with one withdrawal.
    async fn other_withdrawal(&self, date: &str, amount: &str) -> (i64, i64) {
        let other = NewAccount::new(self.alice_id, "Old bank", AccountType::Checking);
        let other = accounts::insert(&self.app.state.db, &other, epoch())
            .await
            .unwrap()
            .id;
        let tx = NewTransaction::new(other, day(date), "RETRAIT DAB 0504", d(amount));
        let tx = transactions::insert(&self.app.state.db, &tx, epoch())
            .await
            .unwrap()
            .id;
        (other, tx)
    }

    async fn rest_categories(&self) -> Vec<(Decimal, Option<i64>)> {
        let mut out = Vec::new();
        for (id, external, amount) in self.rows().await {
            if external.starts_with("rest:") {
                out.push((amount, self.category(id).await));
            }
        }
        out.sort_unstable_by_key(|r| r.0);
        out
    }
}

/// Hidden account, a link by hand that flagged its computed share, withdrawals already a transfer.
#[tokio::test]
async fn activation_keeps_the_budget_with_hidden_accounts_flagged_shares_and_transfers() {
    let home = Home::new(
        entries(),
        &[
            WITHDRAWAL_1,
            WITHDRAWAL_2,
            ("2025-11-04", "RETRAIT DAB 0504 A", "-50.00"),
            ("2025-11-05", "RETRAIT DAB 0504 B", "-30.00"),
        ],
    )
    .await;
    let (hidden, _) = home.other_withdrawal("2025-11-08", "-70.00").await;
    home.sql("UPDATE account SET hidden = true WHERE id = $1", hidden)
        .await;
    let transfer = home.category_of("virement-interne").await;
    // B2: hidden. B3: an old link by hand flagged the share it computed.
    assert_eq!(home.link("climbing", home.bank[1]).await, 204);
    home.sql(
        "UPDATE \"transaction\" SET personal_share_manual = true WHERE id = $1",
        home.bank[1],
    )
    .await;
    // I4: a transfer before activation, one unlinked and one linked to an expense.
    home.categorize(home.bank[2], transfer).await;
    assert_eq!(home.link("first", home.bank[3]).await, 204);
    home.categorize(home.bank[3], transfer).await;

    let before = budget(home.months().await);
    home.activate().await;
    assert_eq!(budget(home.months().await), before);
    assert_eq!(home.balance().await, Decimal::ZERO);
    assert_eq!(
        home.amounts("atm").await,
        amounts(&["30", "50", "200", "300"])
    );
    let rest = home.rest_categories().await;
    assert_eq!(rest.len(), 3, "{rest:?}");
    assert!(rest.contains(&(d("-50"), Some(transfer))), "{rest:?}");
    let entry = home.entry("climbing").await;
    assert_eq!(
        d(&num(
            &entry["matchedTransactions"][0]["personalSharePercent"]
        )),
        d("50")
    );
    let typed: bool = db::query_scalar(
        "SELECT personal_share_manual FROM \"transaction\" WHERE external_id LIKE 'tri:%climbing'",
    )
    .fetch_one(&home.app.state.db)
    .await
    .unwrap();
    assert!(!typed);
}

/// B1, I1 and the refusal of a share typed on a converted withdrawal.
#[tokio::test]
async fn a_withdrawal_back_as_a_transfer_enters_again_with_its_origin() {
    let home = Home::new(entries(), &[WITHDRAWAL_1]).await;
    let transfer = home.category_of("virement-interne").await;
    let restaurants = home.category_of("restaurants").await;
    home.activate().await;
    let before = budget(home.months().await);

    let share = home
        .alice
        .patch(&format!("/api/transactions/{}", home.bank[0]))
        .json(&json!({ "personalSharePercent": 50 }))
        .send()
        .await;
    assert_eq!(share.status, 400, "{}", share.text());
    assert_eq!(share.json()["code"], "CASH_WITHDRAWAL_SHARE");

    home.categorize(home.bank[0], restaurants).await;
    assert!(home.amounts("atm").await.is_empty());
    home.categorize(home.bank[0], transfer).await;
    assert_eq!(home.amounts("atm").await, amounts(&["300"]));
    assert_eq!(
        home.rest_categories().await,
        [(d("-300"), Some(restaurants))]
    );
    assert_eq!(budget(home.months().await), before);

    // A rule or the detector called it a transfer: no hand involved.
    let automatic = home
        .bank_row("2025-12-20", "Retrait carte : NOM", "-60.00")
        .await;
    db::query("UPDATE \"transaction\" SET category_id = $2 WHERE id = $1")
        .bind(automatic)
        .bind(transfer)
        .execute(&home.app.state.db)
        .await
        .unwrap();
    home.sync().await;
    assert_eq!(home.amounts("atm").await, amounts(&["60", "300"]));
}

/// B2 and I2: what entered is checked again each time, and leaves as it came.
#[tokio::test]
async fn a_withdrawal_that_is_no_longer_eligible_leaves_the_wallet_as_it_came() {
    let home = Home::new(entries(), &[WITHDRAWAL_1, WITHDRAWAL_2]).await;
    let restaurants = home.category_of("restaurants").await;
    home.categorize(home.bank[0], restaurants).await;
    assert_eq!(home.link("climbing", home.bank[1]).await, 204);
    home.activate().await;
    let account = home.account_of(home.bank[0]).await;

    home.sql("UPDATE account SET hidden = true WHERE id = $1", account)
        .await;
    home.sync().await;
    assert!(home.amounts("atm").await.is_empty());
    assert!(home.amounts("rest").await.is_empty());
    assert!(home.amounts("tri").await.is_empty());
    assert_eq!(home.category(home.bank[0]).await, Some(restaurants));
    let entry = home.entry("climbing").await;
    assert_eq!(
        entry["matchedTransactions"][0]["id"].as_i64(),
        Some(home.bank[1])
    );
    assert_eq!(shares(&home, home.bank[1]).await, Some(d("78.125")));

    home.sql("UPDATE account SET hidden = false WHERE id = $1", account)
        .await;
    home.sync().await;
    assert_eq!(home.amounts("atm").await, amounts(&["200", "300"]));
    assert_eq!(home.amounts("tri").await, amounts(&["-87.50"]));

    home.sql(
        "UPDATE \"transaction\" SET budget_neutral = true WHERE id = $1",
        home.bank[0],
    )
    .await;
    home.sync().await;
    assert_eq!(home.amounts("atm").await, amounts(&["200"]));
}

async fn shares(home: &Home, tx: i64) -> Option<Decimal> {
    db::query_scalar("SELECT personal_share_percent FROM \"transaction\" WHERE id = $1")
        .bind(tx)
        .fetch_one(&home.app.state.db)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_second_count_of_the_day_replaces_the_first() {
    let home = Home::new(entries(), &[WITHDRAWAL_1]).await;
    home.activate().await;
    let count =
        |amount: &'static str| home.post("/api/cash-wallet/count", json!({ "amount": d(amount) }));
    assert_eq!(count("50").await, 204);
    assert_eq!(count("70").await, 204);
    assert_eq!(home.amounts("count").await, amounts(&["70"]));
    assert_eq!(home.balance().await, d("70"));
    assert_eq!(count("0").await, 204);
    assert!(home.amounts("count").await.is_empty());
}

#[tokio::test]
async fn an_old_sale_is_spent_in_the_category_of_the_withdrawals() {
    let home = Home::new(entries(), &[WITHDRAWAL_1]).await;
    let restaurants = home.category_of("restaurants").await;
    home.categorize(home.bank[0], restaurants).await;
    home.activate().await;
    assert_eq!(home.cash("sale").await, 204);
    assert_eq!(
        home.rest_categories().await,
        [
            (d("-300"), Some(restaurants)),
            (d("-50"), Some(restaurants))
        ]
    );
}

/// The screens find the wallet by this flag: without it none of its buttons shows.
#[tokio::test]
async fn the_accounts_say_which_one_is_the_cash_wallet() {
    let home = Home::new(entries(), &[WITHDRAWAL_1]).await;
    home.activate().await;
    let wallet = home.wallet().await;
    let bank = home.account_of(home.bank[0]).await;
    let list = home.alice.get("/api/accounts").send().await.json();
    for account in list.as_array().unwrap() {
        let is_wallet = account["id"].as_i64() == Some(wallet);
        assert_eq!(account["isCashWallet"].as_bool(), is_wallet.then_some(true));
        assert!(account.get("externalAccountId").is_none());
    }
    for (id, flag) in [(wallet, Some(true)), (bank, None)] {
        let account = home.alice.get(&format!("/api/accounts/{id}")).send().await;
        assert_eq!(account.json()["isCashWallet"].as_bool(), flag);
    }
}
