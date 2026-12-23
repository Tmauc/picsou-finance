//! One payment behind several Tricount expenses, through the API.

use picsou::db;
use picsou::ledger::accounts::{self, NewAccount};
use picsou::ledger::model::{AccountType, NewTransaction};
use picsou::ledger::transactions;
use picsou::testing::{Client, TestApp};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::tricount::{
    d, day, epoch, insert_bank_account, mount_tricount_mocks, num, registry_of, shared_entry,
};

const KEY: &str = "SyntheticKey12345";
const ORDER: (&str, &str, &str) = ("2025-12-10", "CB AMAZON", "-28.97");

/// An expense Alice paid: `partner` of its `total` is Partner's.
fn expense(uuid: &str, total: &str, partner: &str) -> Value {
    let alice = (d(total) - d(partner)).to_string();
    shared_entry(
        [uuid, "NORMAL", "Alice", "2025-12-10"],
        &format!("-{total}"),
        [&format!("-{alice}"), &format!("-{partner}")],
    )
}

/// The example: 16.50 all Partner's, 12.00 by half, one payment of 28.97.
fn order() -> Vec<Value> {
    vec![
        expense("a", "16.50", "16.50"),
        expense("b", "12.00", "6.00"),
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
        home.connection = home.connect(KEY).await;
        home
    }

    async fn connect(&self, key: &str) -> i64 {
        let created = self
            .alice
            .post("/api/tricount/connections")
            .json(&json!({ "urlOrKey": key, "selfAlias": "Alice" }))
            .send()
            .await;
        assert_eq!(created.status, 201, "{}", created.text());
        created.json()["connection"]["id"].as_i64().unwrap()
    }

    async fn sync(&self) {
        let path = format!("/api/tricount/connections/{}/sync", self.connection);
        let done = self.alice.post(&path).send().await;
        assert_eq!(done.status, 200, "{}", done.text());
    }

    async fn registry(&self, entries: Vec<Value>) {
        self.server.reset().await;
        mount_tricount_mocks(&self.server, registry_of(entries)).await;
        self.sync().await;
    }

    async fn list(&self, connection: i64, status: &str) -> Value {
        let path = format!("/api/tricount/connections/{connection}/entries?status={status}");
        self.alice.get(&path).send().await.json()
    }

    async fn entry(&self, uuid: &str) -> Value {
        let list = self.list(self.connection, "ALL").await;
        list["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["externalUuid"] == uuid)
            .unwrap_or_else(|| panic!("no entry {uuid}"))
            .clone()
    }

    async fn id(&self, uuid: &str) -> i64 {
        self.entry(uuid).await["id"].as_i64().unwrap()
    }

    /// The status, and the problem code when refused.
    async fn post(&self, path: &str, body: Value) -> (u16, String) {
        let answer = self.alice.post(path).json(&body).send().await;
        let status = answer.status.as_u16();
        let code = if status < 300 {
            String::new()
        } else {
            answer.json()["code"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        };
        (status, code)
    }

    async fn act(&self, uuid: &str, action: &str, body: Value) -> (u16, String) {
        let path = format!("/api/tricount/entries/{}/{action}", self.id(uuid).await);
        self.post(&path, body).await
    }

    async fn link(&self, uuid: &str, txs: &[i64]) -> u16 {
        self.act(uuid, "match", json!({ "transactionIds": txs }))
            .await
            .0
    }

    async fn candidates(&self, uuid: &str, query: &str) -> Vec<Value> {
        let path = format!(
            "/api/tricount/entries/{}/candidates{query}",
            self.id(uuid).await
        );
        let offered = self.alice.get(&path).send().await.json();
        offered.as_array().unwrap().clone()
    }

    async fn shares(&self) -> Vec<Option<String>> {
        let mut out = Vec::new();
        for id in &self.bank {
            let share: Option<Decimal> = db::query_scalar(
                "SELECT personal_share_percent FROM \"transaction\" WHERE id = $1",
            )
            .bind(*id)
            .fetch_one(&self.app.state.db)
            .await
            .unwrap();
            out.push(share.map(|s| s.normalize().to_string()));
        }
        out
    }

    async fn spent_in_december(&self) -> Decimal {
        let body = self
            .alice
            .get("/api/spending/by-category?period=CUSTOM&from=2025-12-01&to=2025-12-31")
            .send()
            .await
            .json();
        d(&num(&body["totalExpense"])).normalize()
    }

    async fn status(&self, uuid: &str) -> String {
        num(&self.entry(uuid).await["matchStatus"])
    }
}

fn share(s: &str) -> Option<String> {
    Some(s.to_owned())
}

fn linked(entry: &Value) -> Vec<i64> {
    let linked = entry["matchedTransactions"].as_array().unwrap();
    linked.iter().map(|t| t["id"].as_i64().unwrap()).collect()
}

fn shared_with(entry: &Value) -> Vec<String> {
    entry["sharedWith"]
        .as_array()
        .map(|all| all.iter().map(|e| num(&e["description"])).collect())
        .unwrap_or_default()
}

#[tokio::test]
async fn one_payment_pays_two_expenses() {
    let t = Home::new(order(), &[ORDER]).await;
    assert_eq!(t.status("a").await, "NEEDS_REVIEW");
    assert_eq!(t.link("a", &t.bank).await, 204);
    assert_eq!(t.shares().await, [share("43.0445")]);

    // A linked payment is only found by searching, with what is left of it.
    assert!(t.candidates("b", "?covered=0").await.is_empty());
    let found = t.candidates("b", "?q=amazon&covered=0").await;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["linkedTo"][0]["description"], "a");
    assert_eq!(d(&num(&found[0]["linkedTo"][0]["totalAmount"])), d("16.50"));
    assert_eq!(d(&num(&found[0]["remainingAmount"])), d("12.47"));
    assert_eq!(num(&found[0]["resultingPersonalSharePercent"]), "22.3334");
    assert_eq!(d(&num(&found[0]["resultingPersonalAmount"])), d("-6.47"));

    assert_eq!(t.link("b", &t.bank).await, 204);
    assert_eq!(t.shares().await, [share("22.3334")]);
    let (a, b) = (t.entry("a").await, t.entry("b").await);
    assert_eq!(shared_with(&a), ["b"]);
    assert_eq!(shared_with(&b), ["a"]);
    assert_eq!(linked(&a), t.bank);
    assert_eq!(linked(&b), t.bank);

    // One gap for the payment, on its first expense.
    let gaps = t.list(t.connection, "GAP").await;
    assert_eq!(gaps["counts"]["gaps"], 1);
    assert_eq!(gaps["entries"].as_array().unwrap().len(), 1);
    let gap = &gaps["entries"][0]["gap"];
    assert_eq!(d(&num(&gap["tricountAmount"])), d("28.50"), "{gap}");
    assert_eq!(d(&num(&gap["bankAmount"])), d("28.97"));
    assert_eq!(d(&num(&gap["amount"])), d("-0.47"));
    assert_eq!(d(&num(&gap["balanceImpact"])), d("-0.37"));
    assert_eq!(d(&num(&gaps["gapSummary"]["amount"])), d("-0.47"));

    // Counted once: the budget, the balance of the couple and its Tricount spending.
    assert_eq!(t.spent_in_december().await, d("6.47"));
    let couple = t
        .alice
        .get("/api/budget/couple-balance")
        .send()
        .await
        .json();
    assert_eq!(d(&num(&couple["tricounts"][0]["balance"])), d("22.50"));
    let window = &couple["windows"][0];
    assert_eq!(
        d(&num(&window["tricountMonthlyAvg"])),
        d("28.50"),
        "{window}"
    );

    t.sync().await;
    assert_eq!(t.shares().await, [share("22.3334")]);
    assert_eq!(shared_with(&t.entry("a").await), ["b"]);
}

#[tokio::test]
async fn a_search_finds_a_payment_and_an_expense_by_their_amount() {
    let t = Home::new(order(), &[ORDER, ("2025-12-11", "CB REF 2897", "-128.00")]).await;
    let found = async |q: &str| -> Vec<String> {
        let offered = t.candidates("b", &format!("?q={q}")).await;
        offered.iter().map(|c| num(&c["description"])).collect()
    };
    for q in ["28%2C97", "28.97", "-28%2C97%20%E2%82%AC", "28"] {
        assert!(found(q).await.contains(&"CB AMAZON".to_owned()), "{q}");
    }
    // The label still matches, and 28 is not 128.
    assert_eq!(found("2897").await, ["CB REF 2897"]);
    assert!(!found("28%2C00").await.contains(&"CB REF 2897".to_owned()));

    assert_eq!(t.link("a", &t.bank[..1]).await, 204);
    let listed = async |q: &str| -> usize {
        let path = format!("ALL&q={q}");
        t.list(t.connection, &path).await["entries"]
            .as_array()
            .unwrap()
            .len()
    };
    // The linked payment, then the total of an expense.
    assert_eq!(listed("28%2C97").await, 1);
    assert_eq!(listed("12").await, 1);
    assert_eq!(listed("99").await, 0);
}

#[tokio::test]
async fn joining_a_payment_linked_before_computes_its_old_flag_again() {
    let t = Home::new(order(), &[ORDER]).await;
    assert_eq!(t.link("a", &t.bank).await, 204);
    // Links by hand used to flag their own share as typed.
    db::query("UPDATE \"transaction\" SET personal_share_manual = true WHERE id = $1")
        .bind(t.bank[0])
        .execute(&t.app.state.db)
        .await
        .unwrap();
    assert_eq!(t.link("b", &t.bank).await, 204);
    assert_eq!(t.shares().await, [share("22.3334")]);
    let a = t.entry("a").await;
    assert_eq!(
        a["matchedTransactions"][0]["sharedWith"][0]["description"],
        "b"
    );
}

#[tokio::test]
async fn taking_one_expense_off_keeps_the_payment_for_the_others() {
    let t = Home::new(order(), &[ORDER]).await;
    assert_eq!(t.link("a", &t.bank).await, 204);
    assert_eq!(t.link("b", &t.bank).await, 204);

    // Unlinked: the other keeps it, and the refusal is remembered.
    assert_eq!(t.act("b", "unlink", json!({})).await.0, 204);
    assert_eq!(t.shares().await, [share("43.0445")]);
    assert_eq!(linked(&t.entry("a").await), t.bank);
    assert!(shared_with(&t.entry("a").await).is_empty());
    let refused: i64 = db::query_scalar("SELECT COUNT(*) FROM tricount_entry_rejection")
        .fetch_one(&t.app.state.db)
        .await
        .unwrap();
    assert_eq!(refused, 1);

    // Ignored.
    assert_eq!(t.link("b", &t.bank).await, 204);
    assert_eq!(t.act("b", "ignore", json!({})).await.0, 204);
    assert_eq!(t.shares().await, [share("43.0445")]);
    assert_eq!(t.status("b").await, "IGNORED");

    // The last one unlinked frees the payment.
    assert_eq!(t.link("b", &t.bank).await, 204);
    assert_eq!(t.act("a", "unlink", json!({})).await.0, 204);
    // 28.97 with 6.00 of Partner's.
    assert_eq!(t.shares().await, [share("79.2889")]);
    assert_eq!(t.act("b", "unlink", json!({})).await.0, 204);
    assert_eq!(t.shares().await, [None]);
}

#[tokio::test]
async fn an_expense_removed_or_edited_in_tricount_weighs_the_payment_again() {
    let t = Home::new(order(), &[ORDER]).await;
    assert_eq!(t.link("a", &t.bank).await, 204);
    assert_eq!(t.link("b", &t.bank).await, 204);

    // 16.50 + 7.00 of Partner's.
    t.registry(vec![
        expense("a", "16.50", "16.50"),
        expense("b", "14.00", "7.00"),
    ])
    .await;
    assert_eq!(t.shares().await, [share("18.8816")]);

    t.registry(vec![expense("a", "16.50", "16.50")]).await;
    assert_eq!(t.shares().await, [share("43.0445")]);
    assert_eq!(linked(&t.entry("a").await), t.bank);

    // Paid by Partner now: it leaves the payment, the other stays.
    t.registry(order()).await;
    assert_eq!(t.link("b", &t.bank).await, 204);
    t.registry(vec![
        expense("a", "16.50", "16.50"),
        shared_entry(
            ["b", "NORMAL", "Partner", "2025-12-10"],
            "-12.00",
            ["-6.00", "-6.00"],
        ),
    ])
    .await;
    assert_eq!(t.status("b").await, "IMPORTED_CO_PAYER");
    assert_eq!(t.shares().await, [share("43.0445")]);
}

#[tokio::test]
async fn the_sync_never_shares_a_payment() {
    let t = Home::new(
        vec![
            expense("a", "16.50", "16.50"),
            expense("b", "16.50", "8.25"),
        ],
        &[("2025-12-10", "CB AMAZON", "-16.50")],
    )
    .await;
    for _ in 0..2 {
        let mut statuses = [t.status("a").await, t.status("b").await];
        statuses.sort();
        assert_eq!(statuses, ["MATCHED_EXACT", "NEEDS_REVIEW"]);
        t.sync().await;
    }
}

#[tokio::test]
async fn a_shared_payment_is_never_applied_to_one_expense() {
    let t = Home::new(order(), &[ORDER]).await;
    assert_eq!(t.link("a", &t.bank).await, 204);
    assert_eq!(t.link("b", &t.bank).await, 204);
    let (a, b) = (t.id("a").await, t.id("b").await);
    for entry in [a, b] {
        let path = format!(
            "/api/tricount/{}/entries/{entry}/apply-bank-amount",
            t.connection
        );
        assert_eq!(
            t.post(&path, json!({})).await,
            (400, "TRICOUNT_SHARED_PAYMENT".to_owned())
        );
    }
    let path = format!("/api/tricount/{}/discrepancies/apply-bulk", t.connection);
    let bulk = t
        .alice
        .post(&path)
        .json(&json!({ "entryIds": [a, b] }))
        .send()
        .await
        .json();
    assert!(bulk["succeeded"].as_array().unwrap().is_empty(), "{bulk}");
    let failed = bulk["failed"].as_array().unwrap();
    assert_eq!(failed.len(), 2);
    assert!(num(&failed[0]["error"]).contains("shared"), "{bulk}");
}

#[tokio::test]
async fn three_expenses_and_a_second_payment_form_one_group() {
    let t = Home::new(
        vec![
            expense("a", "30.00", "30.00"),
            expense("b", "10.00", "5.00"),
            expense("c", "20.00", "10.00"),
        ],
        &[
            ("2025-12-10", "CB ONE", "-40.00"),
            ("2025-12-11", "CB TWO", "-20.00"),
        ],
    )
    .await;
    let (one, two) = (t.bank[0], t.bank[1]);
    // `a` is paid by two payments, of which `b` shares one and `c` the other.
    assert_eq!(t.link("a", &[one, two]).await, 204);
    assert_eq!(t.link("b", &[one]).await, 204);
    assert_eq!(t.link("c", &[two]).await, 204);
    // 60.00 paid, 45.00 of it Partner's.
    assert_eq!(t.shares().await, [share("25"), share("25")]);
    assert_eq!(shared_with(&t.entry("b").await), ["a", "c"]);
    assert_eq!(t.list(t.connection, "GAP").await["counts"]["gaps"], 0);
    assert_eq!(t.spent_in_december().await, d("15"));

    // Without `a`, two groups.
    assert_eq!(t.act("a", "unlink", json!({})).await.0, 204);
    assert_eq!(t.shares().await, [share("87.5"), share("50")]);

    // Three expenses on one payment.
    assert_eq!(t.link("a", &[one]).await, 204);
    assert_eq!(t.link("c", &[one]).await, 204);
    // 40.00 paid, 45.00 of it Partner's: nothing is left to the member.
    assert_eq!(t.shares().await, [share("0"), None]);
}

#[tokio::test]
async fn a_typed_share_stays_and_a_deleted_payment_is_weighed_at_the_next_sync() {
    let t = Home::new(order(), &[ORDER, ("2025-12-11", "CB REST", "-10.00")]).await;
    let (big, rest) = (t.bank[0], t.bank[1]);
    db::query(
        "UPDATE \"transaction\" SET personal_share_percent = 70, personal_share_manual = true \
         WHERE id = $1",
    )
    .bind(rest)
    .execute(&t.app.state.db)
    .await
    .unwrap();
    assert_eq!(t.link("a", &[big, rest]).await, 204);
    assert_eq!(t.link("b", &[big]).await, 204);
    // 38.97 paid, 22.50 of it Partner's.
    assert_eq!(t.shares().await, [share("42.2633"), share("70")]);

    // A bank row replaced by a resync goes with its links: what is left is weighed again.
    let extra = t.bank[1];
    db::query("DELETE FROM \"transaction\" WHERE id = $1")
        .bind(extra)
        .execute(&t.app.state.db)
        .await
        .unwrap();
    let mut t = t;
    t.bank.truncate(1);
    t.sync().await;
    assert_eq!(t.shares().await, [share("22.3334")]);
}

#[tokio::test]
async fn an_income_and_cash_never_share_a_transaction() {
    let t = Home::new(
        vec![
            expense("a", "20.00", "10.00"),
            expense("b", "20.00", "10.00"),
            shared_entry(
                ["sale", "INCOME", "Alice", "2025-12-10"],
                "50.00",
                ["25.00", "25.00"],
            ),
            shared_entry(
                ["refund", "INCOME", "Alice", "2025-12-10"],
                "50.00",
                ["25.00", "25.00"],
            ),
        ],
        &[
            ("2025-12-10", "Retrait carte : NOM", "-100.00"),
            ("2025-12-10", "VIR SALE", "80.00"),
        ],
    )
    .await;
    let (atm, credit) = (t.bank[0], t.bank[1]);
    assert_eq!(t.link("sale", &[credit]).await, 204);
    assert_eq!(t.link("refund", &[credit]).await, 400);
    assert_eq!(t.link("a", &[credit]).await, 400);
    assert!(t.candidates("refund", "?q=sale").await.is_empty());

    assert_eq!(t.link("a", &[atm]).await, 204);
    assert_eq!(t.link("sale", &[atm]).await, 400);
    assert!(t.candidates("b", "?q=retrait").await.is_empty());
    assert_eq!(
        t.act("b", "match", json!({ "transactionIds": [atm] }))
            .await,
        (400, "TRICOUNT_CASH_NOT_SHARED".to_owned())
    );

    // Nor does cash complete a shared payment, once the wallet is open.
    let other = NewAccount::new(t.alice_id, "Other", AccountType::Checking);
    let other = accounts::insert(&t.app.state.db, &other, epoch())
        .await
        .unwrap()
        .id;
    let row = NewTransaction::new(other, day("2025-12-10"), "CB SHOP", d("-15.00"));
    let shop = transactions::insert(&t.app.state.db, &row, epoch())
        .await
        .unwrap()
        .id;
    assert_eq!(t.act("a", "unlink", json!({})).await.0, 204);
    assert_eq!(t.link("a", &[shop]).await, 204);
    assert_eq!(t.link("b", &[shop]).await, 204);
    assert_eq!(t.post("/api/cash-wallet", json!({})).await.0, 201);
    assert_eq!(
        t.act("a", "cash", json!({})).await,
        (400, "TRICOUNT_SHARED_PAYMENT".to_owned())
    );
}

#[tokio::test]
async fn removing_a_tricount_weighs_a_payment_it_shared_with_another() {
    const OTHER: &str = "SyntheticKey67890";
    let t = Home::new(vec![expense("a", "16.50", "16.50")], &[ORDER]).await;
    Mock::given(method("GET"))
        .and(path("/v1/user/9001/registry"))
        .and(query_param("public_identifier_token", OTHER))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(registry_of(vec![expense("b", "12.00", "6.00")])),
        )
        .mount(&t.server)
        .await;
    let second = t.connect(OTHER).await;
    assert_eq!(t.link("a", &t.bank).await, 204);
    let b = t.list(second, "ALL").await["entries"][0]["id"]
        .as_i64()
        .unwrap();
    let path = format!("/api/tricount/entries/{b}/match");
    assert_eq!(
        t.post(&path, json!({ "transactionIds": t.bank })).await.0,
        204
    );
    assert_eq!(t.shares().await, [share("22.3334")]);

    let gone = t
        .alice
        .delete(&format!("/api/tricount/connections/{second}"))
        .send()
        .await;
    assert_eq!(gone.status, 204, "{}", gone.text());
    assert_eq!(t.shares().await, [share("43.0445")]);
}

#[tokio::test]
async fn a_shared_swile_complement_keeps_its_pair_and_its_category() {
    const CHARGE: &str = "Transaction carte : Swile";
    let t = Home::new(
        vec![expense("a", "30.00", "15.00"), expense("b", "2.00", "1.00")],
        &[
            ("2025-12-10", CHARGE, "-50.00"),
            (
                "2025-12-12",
                "Annulation de la transaction carte du 12/12/2025 : Swile",
                "43.00",
            ),
        ],
    )
    .await;
    let (charge, refund) = (t.bank[0], t.bank[1]);
    let mut swile = NewAccount::new(t.alice_id, "Swile", AccountType::Checking);
    swile.exclude_from_net_worth = true;
    let swile = accounts::insert(&t.app.state.db, &swile, epoch())
        .await
        .unwrap()
        .id;
    let row = NewTransaction::new(swile, day("2025-12-10"), "Chez Test", d("-25.00"));
    let voucher = transactions::insert(&t.app.state.db, &row, epoch())
        .await
        .unwrap()
        .id;
    let category = async |kind: &str| -> i64 {
        db::query_scalar(&format!(
            "SELECT id FROM category WHERE member_id = $1 AND {kind} ORDER BY id LIMIT 1"
        ))
        .bind(t.alice_id)
        .fetch_one(&t.app.state.db)
        .await
        .unwrap()
    };
    let groceries = category("kind = 'EXPENSE'::category_kind").await;
    let transfer = category("slug = 'virement-interne'").await;
    for (id, value) in [(voucher, groceries), (charge, transfer), (refund, transfer)] {
        db::query("UPDATE \"transaction\" SET category_id = $2 WHERE id = $1")
            .bind(id)
            .bind(value)
            .execute(&t.app.state.db)
            .await
            .unwrap();
    }
    let of_charge = async || -> Option<i64> {
        db::query_scalar("SELECT category_id FROM \"transaction\" WHERE id = $1")
            .bind(charge)
            .fetch_one(&t.app.state.db)
            .await
            .unwrap()
    };

    // `a` takes the voucher and the complement, `b` shares the complement: both rows come.
    assert_eq!(t.link("a", &[voucher, charge]).await, 204);
    assert_eq!(t.link("b", &[charge]).await, 204);
    assert_eq!(linked(&t.entry("b").await), [charge]);
    assert_eq!(of_charge().await, Some(groceries));
    // 32.00 paid, 16.00 of it Partner's, the net of the complement counted once.
    assert_eq!(t.spent_in_december().await, d("16"));

    // Without `a`, `b` holds the pair alone: no voucher, so the charge is a transfer again.
    assert_eq!(t.act("a", "unlink", json!({})).await.0, 204);
    assert_eq!(of_charge().await, Some(transfer));
    assert_eq!(linked(&t.entry("b").await), [charge]);

    assert_eq!(t.link("a", &[voucher, charge]).await, 204);
    assert_eq!(of_charge().await, Some(groceries));
    assert_eq!(t.act("b", "unlink", json!({})).await.0, 204);
    assert_eq!(of_charge().await, Some(groceries));
    assert_eq!(t.act("a", "unlink", json!({})).await.0, 204);
    assert_eq!(of_charge().await, Some(transfer));
}

#[tokio::test]
async fn a_refused_swile_line_leaves_a_shared_payment_to_the_others() {
    let t = Home::new(order(), &[ORDER]).await;
    let line = |id: &str, status: &str| {
        json!({ "id": id, "date": "2025-12-10", "name": id, "amount": { "value": -1000 },
                "transactions": [{ "status": status, "amount": { "value": -1000 } }] })
    };
    let import = async |status: &str| {
        let content = json!([line("voucher", status)]).to_string();
        let answer = t
            .alice
            .post("/api/swile/import")
            .json(&json!({ "content": content }))
            .send()
            .await;
        assert!(answer.status.is_success(), "{}", answer.text());
    };
    import("CAPTURED").await;
    let voucher: i64 = db::query_scalar("SELECT id FROM \"transaction\" WHERE external_id = $1")
        .bind("swile:voucher")
        .fetch_one(&t.app.state.db)
        .await
        .unwrap();
    assert_eq!(t.link("a", &[t.bank[0], voucher]).await, 204);
    assert_eq!(t.link("b", &t.bank).await, 204);
    // 38.97 paid, 22.50 of it Partner's.
    assert_eq!(t.shares().await, [share("42.2633")]);
    import("DECLINED").await;
    assert_eq!(t.shares().await, [share("22.3334")]);
    assert_eq!(linked(&t.entry("a").await), t.bank);
    assert_eq!(shared_with(&t.entry("a").await), ["b"]);
}
