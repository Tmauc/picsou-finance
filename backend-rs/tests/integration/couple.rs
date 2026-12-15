//! Two members of one household, Alice who owns the joint account and Bob who holds half of it:
//! what Bob reads, what stays Alice's, and the figures they share. Carol shares nothing.
//! Alice is the administrator, the only one who may add a member to a split.

use picsou::ledger::accounts::{self, NewAccount};
use picsou::ledger::model::{Account, AccountType, NewTransaction};
use picsou::ledger::transactions;
use picsou::ledger::transfers::pair_recent;
use picsou::testing::{ADMIN_USERNAME, Client, Response, TestApp, epoch};
use rust_decimal::Decimal;
use serde_json::{Value, json};

const PASSWORD: &str = "password-1234";
const JOINT_IBAN: &str = "FR7630006000011234567890189";

fn d(v: &str) -> Decimal {
    v.parse().unwrap()
}

fn amount(v: &Value) -> Decimal {
    d(&v.to_string())
}

struct Person {
    id: i64,
    client: Client,
}

impl Person {
    async fn get(&self, path: &str) -> Value {
        let r = self.client.get(path).send().await;
        assert_eq!(r.status, 200, "{path}: {}", r.text());
        r.json()
    }

    async fn category(&self, name: &str) -> i64 {
        let all = self.get("/api/categories").await;
        all.as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == name)
            .unwrap_or_else(|| panic!("no category {name} in {all}"))["id"]
            .as_i64()
            .unwrap()
    }

    async fn envelope(&self, category: i64, limit: i64, scope: &str) -> Response {
        self.client
            .post("/api/budgets")
            .json(&json!({"categoryId": category, "monthlyLimit": limit, "scope": scope}))
            .send()
            .await
    }

    async fn edit_envelope(&self, id: &Value, category: i64, limit: i64) -> Response {
        self.client
            .put(&format!("/api/budgets/{id}"))
            .json(&json!({"categoryId": category, "monthlyLimit": limit}))
            .send()
            .await
    }
}

struct Household {
    app: TestApp,
    alice: Person,
    bob: Person,
    carol: Person,
    joint: Account,
}

async fn person(app: &TestApp, name: &str) -> Person {
    let (_, id) = app.create_member(name, PASSWORD).await;
    Person {
        id,
        client: app.login(name, PASSWORD).await,
    }
}

impl Household {
    async fn new() -> Self {
        let app = TestApp::with_admin().await;
        let admin = picsou::auth::users::find_by_username(&app.state.db, ADMIN_USERNAME)
            .await
            .unwrap()
            .unwrap();
        let alice = Person {
            id: admin.member_id,
            client: app.login_admin().await,
        };
        let bob = person(&app, "bob").await;
        let carol = person(&app, "carol").await;
        let mut draft = NewAccount::new(alice.id, "Joint", AccountType::Checking);
        draft.iban = Some(JOINT_IBAN.to_owned());
        let joint = accounts::insert(&app.state.db, &draft, epoch())
            .await
            .unwrap();
        let home = Self {
            app,
            alice,
            bob,
            carol,
            joint,
        };
        home.share(&home.joint).await;
        home
    }

    async fn set_shares(&self, account: &Account, shares: Value) {
        let r = self
            .alice
            .client
            .put(&format!("/api/accounts/{}/ownership", account.id))
            .json(&json!({ "shares": shares }))
            .send()
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
    }

    /// Splits an account in two, through the API as Alice does it.
    async fn share(&self, account: &Account) {
        let half = |id: i64| json!({"memberId": id, "sharePercent": 50});
        self.set_shares(account, json!([half(self.alice.id), half(self.bob.id)]))
            .await;
    }

    async fn account(&self, owner: &Person, name: &str, kind: AccountType) -> Account {
        let draft = NewAccount::new(owner.id, name, kind);
        accounts::insert(&self.app.state.db, &draft, epoch())
            .await
            .unwrap()
    }

    async fn tx(
        &self,
        account: &Account,
        date: &str,
        value: &str,
        label: &str,
        category: Option<i64>,
    ) -> i64 {
        let mut row = NewTransaction::new(account.id, date.parse().unwrap(), label, d(value));
        row.category_id = category;
        transactions::insert(&self.app.state.db, &row, epoch())
            .await
            .unwrap()
            .id
    }

    async fn pair(&self, member: &Person) -> usize {
        let now = self.app.state.clock.now();
        pair_recent(&self.app.state.db, member.id, now.date_naive(), now)
            .await
            .unwrap()
    }

    /// The member whose category a row carries, and its kind.
    async fn category_of(&self, tx: i64) -> Option<(i64, String)> {
        picsou::db::query_as(
            "SELECT c.member_id, c.kind::text FROM \"transaction\" t \
             JOIN category c ON c.id = t.category_id WHERE t.id = $1",
        )
        .bind(tx)
        .fetch_optional(&self.app.state.db)
        .await
        .unwrap()
    }
}

#[tokio::test]
async fn a_co_owner_reads_the_transactions_of_the_joint_account_and_changes_none() {
    let h = Household::new().await;
    let private = h.account(&h.alice, "Private", AccountType::Checking).await;
    let food = h.alice.category("Courses").await;
    let row = h
        .tx(&h.joint, "2026-01-05", "-80", "Market", Some(food))
        .await;
    h.tx(&private, "2026-01-05", "-9", "Secret", None).await;

    let path = format!("/api/accounts/{}/transactions", h.joint.id);
    let seen = h.bob.get(&path).await;
    assert_eq!(seen.as_array().unwrap().len(), 1, "{seen}");
    assert_eq!(seen[0]["description"], "Market");
    assert_eq!(seen[0]["categoryId"], h.bob.category("Courses").await);
    assert_eq!(h.alice.get(&path).await[0]["categoryId"], food);

    // An unshared account does not exist for Bob, nor the joint one for Carol.
    let hidden = h
        .bob
        .client
        .get(&format!("/api/accounts/{}/transactions", private.id))
        .send()
        .await;
    assert_eq!(hidden.status, 404);
    assert_eq!(h.carol.client.get(&path).send().await.status, 404);

    let account = format!("/api/accounts/{}", h.joint.id);
    let edit = json!({"name": "Mine", "type": "CHECKING", "currency": "EUR",
        "currentBalance": 1, "isManual": false, "color": "#6366f1"});
    let entry = json!({"date": "2026-01-06", "description": "x", "amount": -1});
    for (person, expected) in [(&h.bob, 403), (&h.carol, 404)] {
        let c = &person.client;
        let attempts = [
            c.put(&account).json(&edit),
            c.delete(&account),
            c.patch(&account).json(&json!({"status": "ACTIVE"})),
            c.put(&format!("{account}/visibility"))
                .json(&json!({"hidden": true})),
            c.get(&format!("{account}/deletion-impact")),
            c.post(&path).json(&entry),
            c.put(&format!("{path}/{row}")).json(&entry),
            c.delete(&format!("{path}/{row}")),
        ];
        for (i, attempt) in attempts.into_iter().enumerate() {
            let r = attempt.send().await;
            assert_eq!(r.status, expected, "attempt {i}: {}", r.text());
        }
    }
    assert_eq!(h.alice.get(&account).await["name"], "Joint");
    assert_eq!(h.alice.get(&path).await.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn only_a_bank_account_opens_its_transactions_to_a_co_owner() {
    let h = Household::new().await;
    let flat = h.account(&h.alice, "Flat", AccountType::RealEstate).await;
    h.share(&flat).await;
    let r = h
        .bob
        .client
        .get(&format!("/api/accounts/{}/transactions", flat.id))
        .send()
        .await;
    assert_eq!(r.status, 404, "{}", r.text());
}

#[tokio::test]
async fn a_row_categorised_by_the_owner_counts_in_the_co_owners_category() {
    let h = Household::new().await;
    let own = h.account(&h.bob, "Bob", AccountType::Checking).await;
    let hers = h.alice.category("Courses").await;
    let his = h.bob.category("Courses").await;
    assert_ne!(hers, his);
    h.tx(&h.joint, "2026-01-05", "-100", "Market", Some(hers))
        .await;
    h.tx(&own, "2026-01-06", "-30", "Bakery", Some(his)).await;
    let moved = h.alice.category("Virement interne").await;
    h.tx(&h.joint, "2026-01-07", "-500", "To savings", Some(moved))
        .await;

    let created = h.bob.envelope(his, 200, "me").await;
    assert_eq!(created.status, 201, "{}", created.text());
    assert_eq!(amount(&created.json()["spent"]), d("80"));
    assert_eq!(
        amount(&h.bob.get("/api/budgets").await[0]["spent"]),
        d("80")
    );

    // One line, not one per owner, and the transfer stays out of the spending.
    let spending = h.bob.get("/api/spending/by-category").await;
    assert_eq!(amount(&spending["totalExpense"]), d("80"));
    let lines = spending["categories"].as_array().unwrap();
    assert_eq!(lines.len(), 1, "{spending}");
    assert_eq!(lines[0]["categoryId"], his);
    let detail = h.bob.get(&format!("/api/spending/category/{his}")).await;
    assert_eq!(amount(&detail["total"]), d("-80"));
    assert_eq!(detail["transactions"].as_array().unwrap().len(), 2);
    let flow = h.bob.get("/api/cashflow/flow").await;
    assert_eq!(amount(&flow["expense"]), d("80"), "{flow}");
    assert_eq!(
        amount(&h.bob.get("/api/cashflow").await["expense"]),
        d("80")
    );
    // Alice's own view did not move.
    let alices = h.alice.get("/api/spending/by-category").await;
    assert_eq!(amount(&alices["totalExpense"]), d("50"));
    assert_eq!(alices["categories"][0]["categoryId"], hers);
}

#[tokio::test]
async fn paying_into_the_joint_account_is_a_transfer_and_not_spending() {
    let h = Household::new().await;
    let own = h.account(&h.bob, "Bob", AccountType::Checking).await;
    let debit = h
        .tx(&own, "2026-01-05", "-1100", "VIR household", None)
        .await;
    let credit = h.tx(&h.joint, "2026-01-07", "1100", "VIR bob", None).await;
    let before = h.bob.get("/api/cashflow").await;
    assert_eq!(amount(&before["expense"]), d("1100"));

    assert_eq!(h.pair(&h.bob).await, 2);

    let transfer = |owner: &Person| Some((owner.id, "TRANSFER".to_owned()));
    assert_eq!(h.category_of(debit).await, transfer(&h.bob));
    assert_eq!(h.category_of(credit).await, transfer(&h.alice));
    let after = h.bob.get("/api/cashflow").await;
    assert_eq!(amount(&after["expense"]), d("0"), "{after}");
    assert_eq!(amount(&after["income"]), d("0"), "{after}");
    assert_eq!(h.pair(&h.bob).await, 0, "a second run changes nothing");
}

#[tokio::test]
async fn both_partners_paying_the_same_sum_are_two_transfers() {
    let h = Household::new().await;
    let hers = h.account(&h.alice, "Alice", AccountType::Checking).await;
    let his = h.account(&h.bob, "Bob", AccountType::Checking).await;
    let rows = [
        h.tx(&hers, "2026-01-05", "-1100", "VIR", None).await,
        h.tx(&his, "2026-01-05", "-1100", "VIR", None).await,
        h.tx(&h.joint, "2026-01-05", "1100", "VIR a", None).await,
        h.tx(&h.joint, "2026-01-06", "1100", "VIR b", None).await,
    ];
    h.pair(&h.bob).await;
    h.pair(&h.alice).await;
    for row in rows {
        assert_eq!(h.category_of(row).await.unwrap().1, "TRANSFER", "row {row}");
    }
}

#[tokio::test]
async fn a_debit_naming_the_joint_iban_is_a_transfer_and_one_naming_a_private_one_is_not() {
    let h = Household::new().await;
    let mut draft = NewAccount::new(h.alice.id, "Private", AccountType::Checking);
    draft.iban = Some("FR1420041010050500013M02606".to_owned());
    accounts::insert(&h.app.state.db, &draft, epoch())
        .await
        .unwrap();
    let own = h.account(&h.bob, "Bob", AccountType::Checking).await;
    let spaced = "VIR SEPA FR76 3000 6000 0112 3456 7890 189";
    let joint = h.tx(&own, "2026-01-05", "-250", spaced, None).await;
    let private = "VIR SEPA FR1420041010050500013M02606";
    let gift = h.tx(&own, "2026-01-05", "-70", private, None).await;
    let carols = h.account(&h.carol, "Carol", AccountType::Checking).await;
    let unrelated = h.tx(&carols, "2026-01-05", "-250", spaced, None).await;

    assert_eq!(h.pair(&h.bob).await, 1);
    h.pair(&h.carol).await;

    assert_eq!(
        h.category_of(joint).await,
        Some((h.bob.id, "TRANSFER".into()))
    );
    assert_eq!(h.category_of(gift).await, None);
    assert_eq!(h.category_of(unrelated).await, None);
}

#[tokio::test]
async fn joint_envelopes_are_the_couples_and_the_others_stay_private() {
    let h = Household::new().await;
    let hers = h.alice.category("Courses").await;
    let his = h.bob.category("Courses").await;
    h.tx(&h.joint, "2026-01-05", "-100", "Market", Some(hers))
        .await;
    let joint = h.alice.envelope(hers, 400, "joint").await;
    assert_eq!(joint.status, 201, "{}", joint.text());
    let id = joint.json()["id"].clone();
    let private = h.alice.envelope(hers, 50, "me").await.json()["id"].clone();

    // The same envelope, on each one's own category, with the whole spending of the account.
    let seen = h.bob.get("/api/budgets?scope=joint").await;
    assert_eq!(seen.as_array().unwrap().len(), 1, "{seen}");
    assert_eq!(seen[0]["id"], id);
    assert_eq!(seen[0]["categoryId"], his);
    assert_eq!(amount(&seen[0]["spent"]), d("100"));
    assert_eq!(h.bob.get("/api/budgets").await, json!([]));
    assert_eq!(h.carol.get("/api/budgets?scope=joint").await, json!([]));
    let twin = h.bob.envelope(his, 300, "joint").await;
    assert_eq!(twin.status, 400, "one joint envelope per category");

    let edited = h.bob.edit_envelope(&id, his, 450).await;
    assert_eq!(edited.status, 200, "{}", edited.text());
    assert_eq!(edited.json()["categoryId"], his);
    let alices = h.alice.get("/api/budgets?scope=joint").await;
    assert_eq!(amount(&alices[0]["monthlyLimit"]), d("450"));
    assert_eq!(alices[0]["categoryId"], hers);

    // Moved to another category by Bob, it is still the same one for Alice.
    let health = h.bob.category("Santé").await;
    assert_eq!(h.bob.edit_envelope(&id, health, 60).await.status, 200);
    let alices = h.alice.get("/api/budgets?scope=joint").await;
    assert_eq!(alices[0]["id"], id);
    assert_eq!(alices[0]["categoryId"], h.alice.category("Santé").await);

    assert_eq!(h.bob.edit_envelope(&private, his, 1).await.status, 404);
    assert_eq!(h.carol.edit_envelope(&id, his, 1).await.status, 404);
    let delete = async |who: &Person, id: &Value| {
        let path = format!("/api/budgets/{id}");
        who.client.delete(&path).send().await.status
    };
    assert_eq!(delete(&h.bob, &private).await, 404);
    assert_eq!(delete(&h.carol, &id).await, 404);
    assert_eq!(delete(&h.bob, &id).await, 204);
    assert_eq!(h.alice.get("/api/budgets?scope=joint").await, json!([]));
    assert_eq!(h.alice.get("/api/budgets").await[0]["id"], private);
}

#[tokio::test]
async fn joint_envelopes_made_before_sharing_show_once_and_part_with_it() {
    let h = Household::new().await;
    h.set_shares(&h.joint, json!([])).await;
    let hers = h.alice.category("Courses").await;
    let his = h.bob.category("Courses").await;
    let first = h.alice.envelope(hers, 400, "joint").await.json();
    let second = h.bob.envelope(his, 300, "joint").await.json();

    h.share(&h.joint).await;
    for person in [&h.alice, &h.bob] {
        let seen = person.get("/api/budgets?scope=joint").await;
        assert_eq!(seen.as_array().unwrap().len(), 1, "{seen}");
        assert_eq!(seen[0]["id"], first["id"]);
    }

    h.set_shares(&h.joint, json!([])).await;
    let alone = h.bob.get("/api/budgets?scope=joint").await;
    assert_eq!(alone.as_array().unwrap().len(), 1);
    assert_eq!(alone[0]["id"], second["id"]);
}
