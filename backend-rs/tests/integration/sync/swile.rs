//! Integration tests for the native Swile connector (wiremocked Swile API + JSON/CSV import).

use chrono::{DateTime, Utc};
use picsou::db;
use picsou::ledger::accounts::{self, NewAccount};
use picsou::ledger::model::AccountType;
use picsou::ledger::transactions;
use picsou::testing::TestApp;
use rust_decimal::Decimal;
use serde_json::{Value, json};
use wiremock::matchers::{
    body_json, body_partial_json, header, method, path, query_param, query_param_is_missing,
};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SYNTHETIC_TOKEN: &str = "synthetic-swile-bearer-token-xyz";

fn d(s: &str) -> Decimal {
    s.parse().unwrap()
}

fn epoch() -> DateTime<Utc> {
    DateTime::from_timestamp(1_765_756_800, 0).unwrap() // 2025-12-15T00:00:00Z
}

fn num(v: &Value) -> String {
    v.as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string())
}

#[tokio::test]
async fn swile_token_connect_sync_encryption_budget_only_account_and_member_isolation() {
    let mock = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/v3/user/operations"))
        .and(header(
            "Authorization",
            format!("Bearer {SYNTHETIC_TOKEN}"),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "operations": [
                {
                    "id": "sw-op-1",
                    "date": "2025-12-10T12:15:00Z",
                    "name": "Picnic Paris",
                    "merchant": { "name": "Picnic" },
                    "type": "PAYMENT",
                    "status": "COMPLETED",
                    "amount": { "value": 1650, "currency": { "iso_3": "EUR", "subunit_to_unit": 100 } }
                },
                {
                    "id": "sw-op-2",
                    "date": "2025-12-01T08:00:00Z",
                    "name": "Rechargement mensuel",
                    "type": "TOP_UP",
                    "status": "COMPLETED",
                    "amount": { "value": 20000, "currency": { "iso_3": "EUR", "subunit_to_unit": 100 } }
                }
            ]
        })))
        .mount(&mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/wallets/get-wallets"))
        .and(header("Authorization", format!("Bearer {SYNTHETIC_TOKEN}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "wallets": [
                {
                    "type": "meal_voucher",
                    "balance": { "value": 183.5, "currency": { "iso3": "EUR" } }
                }
            ]
        })))
        .mount(&mock)
        .await;

    let app = TestApp::builder()
        .env("SWILE_API_URL", mock.uri())
        .env("SWILE_AUTH_URL", mock.uri())
        .env("SWILE_WALLETS_URL", mock.uri())
        .with_admin()
        .spawn()
        .await;
    app.clock.set(epoch());

    let (_, alice_id) = app.create_member("alice", "password-1234").await;
    let alice = app.login("alice", "password-1234").await;
    let (_, _bob_id) = app.create_member("bob", "password-1234").await;
    let bob = app.login("bob", "password-1234").await;

    // Seed a regular checking account (1000 EUR) so we can verify Swile adds 0 to net worth.
    let mut bank_draft = NewAccount::new(alice_id, "Main Bank", AccountType::Checking);
    bank_draft.current_balance = d("1000");
    accounts::insert(&app.state.db, &bank_draft, epoch())
        .await
        .unwrap();

    // Seed a categorization rule for Picnic so we verify auto-categorization runs on Swile sync.
    let courses_id: i64 = db::query_scalar(
        "INSERT INTO category (member_id, name, slug, kind, color, icon, sort_order, is_default, archived, created_at, updated_at) \
         VALUES ($1, 'Courses', 'courses', 'EXPENSE', '#22c55e', 'shopping-cart', 1, true, false, $2, $2) RETURNING id",
    )
    .bind(alice_id)
    .bind(epoch())
    .fetch_one(&app.state.db)
    .await
    .unwrap();

    // 1. Initial status is disconnected.
    let initial = alice.get("/api/swile/status").send().await;
    assert_eq!(initial.status, 200);
    assert_eq!(initial.json()["connected"], false);

    // 2. Connect with Bearer token -> creates budget-only account & imports 2 operations.
    let connected = alice
        .post("/api/swile/connect")
        .json(&json!({ "token": format!("Bearer {SYNTHETIC_TOKEN}") }))
        .send()
        .await;
    assert_eq!(connected.status, 201, "{}", connected.text());
    let body = connected.json();
    assert_eq!(body["imported"], 2);
    assert_eq!(body["skippedDuplicates"], 0);
    assert_eq!(body["status"]["connected"], true);
    assert_eq!(body["status"]["authMode"], "TOKEN");
    assert_eq!(body["status"]["excludeFromNetWorth"], true);
    assert_eq!(body["status"]["hasStoredToken"], true);
    assert_eq!(d(&num(&body["status"]["currentBalance"])), d("183.50"));
    assert_eq!(body["status"]["transactionCount"], 2);
    let account_id = body["status"]["accountId"].as_i64().unwrap();

    // Verify stored token in DB is encrypted (never stored in cleartext).
    let stored_ciphertext: String =
        db::query_scalar("SELECT encrypted_session FROM swile_connection WHERE member_id = $1")
            .bind(alice_id)
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    assert!(!stored_ciphertext.contains(SYNTHETIC_TOKEN));

    // Verify auto-categorization categorized the Picnic transaction via merchant KB!
    let txs = transactions::find_by_account_newest_first(&app.state.db, account_id)
        .await
        .unwrap();
    assert_eq!(txs.len(), 2);
    let picnic_tx = txs
        .iter()
        .find(|t| t.external_id.as_deref() == Some("swile:sw-op-1"))
        .unwrap();
    assert_eq!(picnic_tx.amount, d("-16.50"));
    assert_eq!(picnic_tx.category_id, Some(courses_id));

    // Verify net worth remains 1000 EUR (Swile 183.50 EUR is exclude_from_net_worth = true!).
    let dash = alice.get("/api/dashboard").send().await.json();
    assert_eq!(d(&num(&dash["totalNetWorth"])), d("1000"));

    // 3. Re-sync is 100% idempotent (0 new, 2 skipped).
    let resync = alice.post("/api/swile/sync").send().await;
    assert_eq!(resync.status, 200, "{}", resync.text());
    let resync_body = resync.json();
    assert_eq!(resync_body["imported"], 0);
    assert_eq!(resync_body["skippedDuplicates"], 2);

    // 4. Member isolation: Bob sees disconnected and cannot sync or delete Alice's connection.
    assert_eq!(
        bob.get("/api/swile/status").send().await.json()["connected"],
        false
    );
    assert_eq!(bob.post("/api/swile/sync").send().await.status, 404);
    assert_eq!(bob.delete("/api/swile/connection").send().await.status, 404);

    // 5. Disconnect with deleteAccount=true removes connection and soft-deletes Swile account.
    let del = alice
        .delete("/api/swile/connection?deleteAccount=true")
        .send()
        .await;
    assert_eq!(del.status, 204, "{}", del.text());
    assert_eq!(
        alice.get("/api/swile/status").send().await.json()["connected"],
        false
    );
}

#[tokio::test]
async fn swile_csv_and_json_import_deduplicates_and_handles_passkey_block_gracefully() {
    let mock = MockServer::start().await;

    // Simulate Swile blocking direct password login with 403 / Passkey challenge.
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(403).set_body_string("<html>Passkey required</html>"))
        .mount(&mock)
        .await;

    let app = TestApp::builder()
        .env("SWILE_API_URL", mock.uri())
        .env("SWILE_AUTH_URL", mock.uri())
        .env("SWILE_WALLETS_URL", mock.uri())
        .with_admin()
        .spawn()
        .await;
    app.clock.set(epoch());

    let (_, _alice_id) = app.create_member("alice", "password-1234").await;
    let alice = app.login("alice", "password-1234").await;

    // Direct password login returns a clear 400 explaining Passkey / token / import fallback.
    let blocked = alice
        .post("/api/swile/connect")
        .json(&json!({
            "email": "alice@example.com",
            "password": "secret-password"
        }))
        .send()
        .await;
    assert_eq!(blocked.status, 400, "{}", blocked.text());
    assert!(blocked.text().contains("Passkey") || blocked.text().contains("session token"));

    // Import CSV operations (Mode B) with current balance override.
    let csv = "Date;Libellé;Montant;Devise\n\
               10/12/2025;Deliveroo Midi;-14,90;EUR\n\
               01/12/2025;Rechargement employeur;180,00;EUR\n";
    let imp1 = alice
        .post("/api/swile/import")
        .json(&json!({
            "format": "csv",
            "content": csv,
            "currentBalance": "165.10"
        }))
        .send()
        .await;
    assert_eq!(imp1.status, 200, "{}", imp1.text());
    let b1 = imp1.json();
    assert_eq!(b1["imported"], 2);
    assert_eq!(b1["skippedDuplicates"], 0);
    assert_eq!(b1["status"]["excludeFromNetWorth"], true);
    assert_eq!(d(&num(&b1["status"]["currentBalance"])), d("165.10"));

    // Re-importing the exact same CSV adds 0 duplicates!
    let imp2 = alice
        .post("/api/swile/import")
        .json(&json!({
            "format": "auto",
            "content": csv
        }))
        .send()
        .await;
    assert_eq!(imp2.status, 200, "{}", imp2.text());
    let b2 = imp2.json();
    assert_eq!(b2["imported"], 0);
    assert_eq!(b2["skippedDuplicates"], 2);
    assert_eq!(b2["status"]["transactionCount"], 2);
}

#[tokio::test]
async fn swile_v3_paginates_with_per_50_and_before_splits_card_and_autocorrects_cents_on_resync() {
    let mock = MockServer::start().await;

    // Page 1: ?per=50 (no `before`), returns integer centimes (with and without subunit_to_unit),
    // a split MealVoucherWallet + CreditCard payment, a CreditCard-only op (must be skipped),
    // and `has_more: true` with no explicit cursor -> triggers fallback `before=<last date>`.
    Mock::given(method("GET"))
        .and(path("/api/v3/user/operations"))
        .and(query_param("per", "50"))
        .and(query_param_is_missing("before"))
        .and(header(
            "Authorization",
            format!("Bearer {SYNTHETIC_TOKEN}"),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "has_more": true,
            "operations": [
                {
                    "id": "omusubi-1",
                    "date": "2025-12-12T12:30:00Z",
                    "name": "Omusubi Gonbei",
                    "amount": { "value": -1670, "currency": { "iso_3": "EUR", "subunit_to_unit": 100 } }
                },
                {
                    "id": "gift-credit-1",
                    "date": "2025-12-11T09:00:00Z",
                    "name": "Gift credit",
                    "amount": { "value": 7500, "currency": { "iso_3": "EUR" } }
                },
                {
                    "id": "split-lunch-1",
                    "date": "2025-12-10T13:15:00Z",
                    "name": "Bistro Mixte",
                    "type": "PAYMENT",
                    "amount": { "value": -2850, "currency": { "iso_3": "EUR", "subunit_to_unit": 100 } },
                    "transactions": [
                        {
                            "payment_method": "Wallets::MealVoucherWallet",
                            "amount": { "value": -2500, "currency": { "iso_3": "EUR", "subunit_to_unit": 100 } }
                        },
                        {
                            "payment_method": "CreditCard",
                            "amount": { "value": -350, "currency": { "iso_3": "EUR", "subunit_to_unit": 100 } }
                        }
                    ]
                },
                {
                    "id": "card-only-1",
                    "date": "2025-12-09T20:00:00Z",
                    "name": "Personal Card Dinner",
                    "type": "PAYMENT",
                    "amount": { "value": -4500, "currency": { "iso_3": "EUR" } },
                    "transactions": [
                        {
                            "payment_method": "CreditCard",
                            "amount": { "value": -4500, "currency": { "iso_3": "EUR" } }
                        }
                    ]
                }
            ]
        })))
        .mount(&mock)
        .await;

    // Page 2: ?per=50&before=2025-12-09T20:00:00Z -> returns 1 older op + explicit pagination.before.
    Mock::given(method("GET"))
        .and(path("/api/v3/user/operations"))
        .and(query_param("per", "50"))
        .and(query_param("before", "2025-12-09T20:00:00Z"))
        .and(header("Authorization", format!("Bearer {SYNTHETIC_TOKEN}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "pagination": { "before": "cursor-page-3" },
            "operations": [
                {
                    "id": "safaya-1",
                    "date": "2025-12-05T12:10:00Z",
                    "name": "Boul. Safaya",
                    "amount": { "value": -890 }
                }
            ]
        })))
        .mount(&mock)
        .await;

    // Page 3: ?per=50&before=cursor-page-3 -> returns a duplicate op + `has_more: true` to prove
    // pagination stops cleanly as soon as a page brings zero new operations!
    Mock::given(method("GET"))
        .and(path("/api/v3/user/operations"))
        .and(query_param("per", "50"))
        .and(query_param("before", "cursor-page-3"))
        .and(header("Authorization", format!("Bearer {SYNTHETIC_TOKEN}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "has_more": true,
            "operations": [
                {
                    "id": "safaya-1",
                    "date": "2025-12-05T12:10:00Z",
                    "name": "Boul. Safaya",
                    "amount": { "value": -890 }
                }
            ]
        })))
        .mount(&mock)
        .await;

    // The wallets come from another host, in euros where the operations are in cents.
    Mock::given(method("GET"))
        .and(path("/api/wallets/get-wallets"))
        .and(header("X-API-Version", "0"))
        .and(header("Authorization", format!("Bearer {SYNTHETIC_TOKEN}")))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "wallets": [
            {
                "id": "w-meal",
                "label": "Titres-resto",
                "type": "meal_voucher",
                "balance": { "value": 910.32, "currency": { "iso3": "EUR" } },
                "dailyAvailableBalance": { "value": 25, "currency": { "iso3": "EUR" } },
                "archivedAt": null,
                "expiredAt": null
            },
            {
                "id": "w-gift",
                "type": "gift",
                "giftType": "christmas",
                "expireOn": "2026-01-31",
                "balance": { "value": 75, "currency": { "iso3": "EUR" } },
                "archivedAt": null,
                "expiredAt": null
            }
        ] })),
        )
        .mount(&mock)
        .await;

    let app = TestApp::builder()
        .env("SWILE_API_URL", mock.uri())
        .env("SWILE_AUTH_URL", mock.uri())
        .env("SWILE_WALLETS_URL", mock.uri())
        .with_admin()
        .spawn()
        .await;
    app.clock.set(epoch());

    let (_, _alice_id) = app.create_member("alice", "password-1234").await;
    let alice = app.login("alice", "password-1234").await;

    let connected = alice
        .post("/api/swile/connect")
        .json(&json!({ "token": SYNTHETIC_TOKEN }))
        .send()
        .await;
    assert_eq!(connected.status, 201, "{}", connected.text());
    let body = connected.json();
    // 4 wallet ops across pages 1 & 2 (card-only-1 excluded; duplicate safaya-1 on page 3 ignored).
    assert_eq!(body["imported"], 4);
    assert_eq!(body["skippedDuplicates"], 0);
    assert_eq!(body["status"]["transactionCount"], 4);
    assert_eq!(d(&num(&body["status"]["currentBalance"])), d("985.32"));

    let wallets = json!([
        {
            "id": "w-meal", "label": "Titres-resto", "kind": "meal_voucher",
            "balanceEur": 910.32, "currency": "EUR", "dailyAvailableEur": 25
        },
        {
            "id": "w-gift", "kind": "gift", "giftType": "christmas",
            "balanceEur": 75, "currency": "EUR", "expireOn": "2026-01-31"
        }
    ]);
    assert_eq!(body["status"]["wallets"], wallets);
    // An import brings no wallet, and forgets none.
    let import = alice
        .post("/api/swile/import")
        .json(&json!({ "format": "json", "content": "[]" }))
        .send()
        .await;
    assert_eq!(import.status, 200, "{}", import.text());
    let status = alice.get("/api/swile/status").send().await.json();
    assert_eq!(status["wallets"], wallets);
    let (_, _) = app.create_member("bob", "password-1234").await;
    let bob = app.login("bob", "password-1234").await;
    assert_eq!(
        bob.get("/api/swile/status").send().await.json()["wallets"],
        json!([])
    );

    let account_id = body["status"]["accountId"].as_i64().unwrap();
    let snapshots = || async {
        let rows: Vec<(chrono::NaiveDate, Decimal)> =
            db::query_as("SELECT date, balance FROM balance_snapshot WHERE account_id = $1")
                .bind(account_id)
                .fetch_all(&app.state.db)
                .await
                .unwrap();
        rows
    };
    assert_eq!(
        snapshots().await,
        [(epoch().date_naive(), d("985.32"))],
        "the balance of the day is recorded"
    );
    let txs = transactions::find_by_account_newest_first(&app.state.db, account_id)
        .await
        .unwrap();
    assert_eq!(txs.len(), 4);
    assert!(
        txs.iter()
            .all(|t| t.external_id.as_deref() != Some("swile:card-only-1"))
    );

    let find_tx = |ext: &str| {
        txs.iter()
            .find(|t| t.external_id.as_deref() == Some(ext))
            .unwrap()
    };
    assert_eq!(find_tx("swile:omusubi-1").amount, d("-16.70"));
    assert_eq!(find_tx("swile:gift-credit-1").amount, d("75.00"));
    assert_eq!(find_tx("swile:split-lunch-1").amount, d("-25.00"));
    assert_eq!(find_tx("swile:safaya-1").amount, d("-8.90"));

    // Simulate legacy bug: overwrite omusubi-1 with raw cents (-1670) and empty description.
    let omusubi_id = find_tx("swile:omusubi-1").id;
    db::query("UPDATE \"transaction\" SET amount = $2, description = '' WHERE id = $1")
        .bind(omusubi_id)
        .bind(d("-1670"))
        .execute(&app.state.db)
        .await
        .unwrap();

    // Resync must self-correct the amount & description in-place with zero duplicates.
    let resync = alice.post("/api/swile/sync").send().await;
    assert_eq!(resync.status, 200, "{}", resync.text());
    let resync_body = resync.json();
    assert_eq!(resync_body["imported"], 0);
    assert_eq!(resync_body["skippedDuplicates"], 4);
    assert_eq!(resync_body["status"]["transactionCount"], 4);

    let fixed = transactions::find_by_account_newest_first(&app.state.db, account_id)
        .await
        .unwrap();
    assert_eq!(fixed.len(), 4);
    let fixed_omusubi = fixed
        .iter()
        .find(|t| t.external_id.as_deref() == Some("swile:omusubi-1"))
        .unwrap();
    assert_eq!(fixed_omusubi.id, omusubi_id);
    assert_eq!(fixed_omusubi.amount, d("-16.70"));
    assert_eq!(fixed_omusubi.description, "Omusubi Gonbei");
    assert_eq!(snapshots().await.len(), 1);
}

#[tokio::test]
async fn a_page_of_card_payments_does_not_end_the_swile_history() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v3/user/operations"))
        .and(query_param_is_missing("before"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "pagination": { "before": "older" },
            "operations": [{
                "id": "card-1",
                "date": "2025-12-10T12:00:00Z",
                "name": "Bistro",
                "amount": { "value": -1200 },
                "transactions": [{ "payment_method": "CreditCard", "amount": { "value": -1200 } }]
            }]
        })))
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v3/user/operations"))
        .and(query_param("before", "older"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "operations": [{
                "id": "lunch-1",
                "date": "2025-12-09T12:00:00Z",
                "name": "Lunch",
                "amount": { "value": -900 }
            }]
        })))
        .mount(&mock)
        .await;
    let app = TestApp::builder()
        .env("SWILE_API_URL", mock.uri())
        .env("SWILE_AUTH_URL", mock.uri())
        .env("SWILE_WALLETS_URL", mock.uri())
        .with_admin()
        .spawn()
        .await;
    app.clock.set(epoch());
    app.create_member("alice", "password-1234").await;
    let alice = app.login("alice", "password-1234").await;
    let connected = alice
        .post("/api/swile/connect")
        .json(&json!({ "token": SYNTHETIC_TOKEN }))
        .send()
        .await;
    assert_eq!(connected.status, 201, "{}", connected.text());
    assert_eq!(connected.json()["imported"], 1);

    // The tenth byte falls inside the last character: a wrong date, not a crash.
    let refused = alice
        .post("/api/swile/import")
        .json(&json!({ "content": "date;libelle;montant\n12/09/202é;Lunch;-9,00" }))
        .send()
        .await;
    assert_eq!(refused.status, 400, "{}", refused.text());
}

/// Operations answered only to `token`; any other session is expired.
async fn mount_operations(mock: &MockServer, token: &str) {
    Mock::given(method("GET"))
        .and(path("/api/v3/user/operations"))
        .and(header("Authorization", format!("Bearer {token}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "id": "op-1",
            "date": "2025-12-10T12:15:00Z",
            "name": "Picnic Paris",
            "type": "PAYMENT",
            "amount": { "value": -1650, "currency": { "iso_3": "EUR", "subunit_to_unit": 100 } }
        }])))
        .mount(mock)
        .await;
}

#[tokio::test]
async fn swile_email_login_takes_the_code_in_a_second_step_and_renews_its_session() {
    let mock = MockServer::start().await;
    // Step 1, as Swile answers it: a 400 that names where the code went, and a cookie.
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .and(body_partial_json(json!({ "grant_type": "password" })))
        .respond_with(
            ResponseTemplate::new(400)
                .insert_header("Set-Cookie", "swile_login=synthetic-cookie; Path=/")
                .insert_header("verified-credentials", "synthetic-verified")
                .set_body_json(json!({
                    "error": "missing_authentication_code",
                    "error_description": "Authentication code is missing",
                    "channel": "email",
                    "recipient": "a***@example.com",
                    "channels": ["email", "sms"]
                })),
        )
        .with_priority(5)
        .mount(&mock)
        .await;
    // Step 2: the same login, its cookie and the code under the name Swile's web login uses.
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .and(header("Cookie", "swile_login=synthetic-cookie"))
        .and(header("X-Swile-Platform", "web"))
        .and(body_json(json!({
            "client_id": "533bf5c8dbd05ef18fd01e2bbbab3d7f69e3511dd08402862b5de63b9a238923",
            "grant_type": "password",
            "username": "alice@example.com",
            "password": "secret-password",
            "authentication_code": "123456"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "first-access", "refresh_token": "first-refresh"
        })))
        .with_priority(1)
        .mount(&mock)
        .await;
    mount_operations(&mock, "first-access").await;

    let app = TestApp::builder()
        .env("SWILE_API_URL", mock.uri())
        .env("SWILE_AUTH_URL", mock.uri())
        .env("SWILE_WALLETS_URL", mock.uri())
        .with_admin()
        .spawn()
        .await;
    app.clock.set(epoch());
    let (_, alice_id) = app.create_member("alice", "password-1234").await;
    let alice = app.login("alice", "password-1234").await;
    app.create_member("bob", "password-1234").await;
    let bob = app.login("bob", "password-1234").await;

    let credentials = json!({ "email": "alice@example.com", "password": "secret-password" });
    let start = || async {
        let response = alice
            .post("/api/swile/connect/start")
            .json(&credentials)
            .send()
            .await;
        assert_eq!(response.status, 200, "{}", response.text());
        assert_eq!(response.json()["status"], "otp_required");
        assert!(!response.text().contains("secret-password"));
        response.json()["challengeId"].as_str().unwrap().to_owned()
    };
    let verify = |id: &str, code: &str| json!({ "challengeId": id, "otpCode": code });

    // A login left alone for ten minutes is forgotten.
    let abandoned = start().await;
    app.clock.set(epoch() + chrono::TimeDelta::minutes(10));
    let late = alice
        .post("/api/swile/connect/verify")
        .json(&verify(&abandoned, "123456"))
        .send()
        .await;
    assert_eq!(late.status, 400, "{}", late.text());

    // Another member cannot finish it, and a wrong code leaves it open.
    let challenge = start().await;
    let stolen = bob
        .post("/api/swile/connect/verify")
        .json(&verify(&challenge, "123456"))
        .send()
        .await;
    assert_eq!(stolen.status, 400);
    let wrong = alice
        .post("/api/swile/connect/verify")
        .json(&verify(&challenge, "000000"))
        .send()
        .await;
    assert_eq!(wrong.status, 400);
    assert_eq!(
        alice.get("/api/swile/status").send().await.json()["connected"],
        false
    );

    let connected = alice
        .post("/api/swile/connect/verify")
        .json(&verify(&challenge, "123456"))
        .send()
        .await;
    assert_eq!(connected.status, 201, "{}", connected.text());
    assert_eq!(connected.json()["imported"], 1);
    assert_eq!(connected.json()["status"]["authMode"], "CREDENTIALS");
    let reused = alice
        .post("/api/swile/connect/verify")
        .json(&verify(&challenge, "123456"))
        .send()
        .await;
    assert_eq!(reused.status, 400);

    let stored = || async {
        let cipher: String =
            db::query_scalar("SELECT encrypted_session FROM swile_connection WHERE member_id = $1")
                .bind(alice_id)
                .fetch_one(&app.state.db)
                .await
                .unwrap();
        assert!(!cipher.contains("refresh"));
        app.state.crypto.decrypt(&cipher).unwrap()
    };
    let plain = stored().await;
    assert!(plain.contains("first-refresh") && !plain.contains("secret-password"));

    // The access token expires: the sync renews it and keeps the new pair.
    mock.reset().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401))
        .with_priority(9)
        .mount(&mock)
        .await;
    mount_operations(&mock, "second-access").await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .and(body_partial_json(json!({
            "grant_type": "refresh_token", "refresh_token": "first-refresh"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "second-access", "refresh_token": "second-refresh"
        })))
        .expect(1)
        .mount(&mock)
        .await;
    for _ in 0..2 {
        let synced = alice.post("/api/swile/sync").send().await;
        assert_eq!(synced.status, 200, "{}", synced.text());
    }
    assert!(stored().await.contains("second-refresh"));
}

#[tokio::test]
async fn swile_login_without_a_code_connects_in_one_step_under_the_chosen_name() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "access_token": "direct-access" })),
        )
        .mount(&mock)
        .await;
    mount_operations(&mock, "direct-access").await;
    let app = TestApp::builder()
        .env("SWILE_API_URL", mock.uri())
        .env("SWILE_AUTH_URL", mock.uri())
        .env("SWILE_WALLETS_URL", mock.uri())
        .with_admin()
        .spawn()
        .await;
    let admin = app.login_admin().await;
    let response = admin
        .post("/api/swile/connect/start")
        .json(&json!({
            "email": "alice@example.com",
            "password": "secret-password",
            "accountName": "Tickets resto"
        }))
        .send()
        .await;
    assert_eq!(response.status, 200, "{}", response.text());
    let body = response.json();
    assert_eq!(body["status"], "connected");
    assert_eq!(body["sync"]["imported"], 1);
    assert_eq!(body["sync"]["status"]["accountName"], "Tickets resto");
}

#[tokio::test]
async fn a_refused_swile_code_keeps_the_challenge_and_no_answer_quotes_a_secret() {
    let mock = MockServer::start().await;
    // Swile's refusals quote what they received, as some servers do.
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "error": "invalid_grant",
            "error_description": "bad secret-password with 000000"
        })))
        .with_priority(9)
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .and(body_partial_json(json!({
            "grant_type": "password", "password": "secret-password"
        })))
        .respond_with(
            ResponseTemplate::new(400)
                .insert_header("verified-credentials", "synthetic-verified")
                .set_body_json(json!({
                    "error": "missing_authentication_code",
                    "error_description": "Authentication code is missing",
                    "channel": "email",
                    "recipient": "a***@example.com",
                    "channels": ["email", "sms"]
                })),
        )
        .with_priority(5)
        .mount(&mock)
        .await;
    // A wrong code is refused like a wrong password (000000) or asked for again (111111).
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .and(body_partial_json(
            json!({ "authentication_code": "000000" }),
        ))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "error": "invalid_grant",
            "error_description": "bad secret-password with 000000"
        })))
        .with_priority(2)
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .and(body_partial_json(json!({
            "grant_type": "password", "authentication_code": "123456"
        })))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "access_token": "mfa-access" })),
        )
        .with_priority(1)
        .mount(&mock)
        .await;
    mount_operations(&mock, "mfa-access").await;
    let app = TestApp::builder()
        .env("SWILE_API_URL", mock.uri())
        .env("SWILE_AUTH_URL", mock.uri())
        .env("SWILE_WALLETS_URL", mock.uri())
        .with_admin()
        .spawn()
        .await;
    let admin = app.login_admin().await;
    let start = async |password: &str| {
        admin
            .post("/api/swile/connect/start")
            .json(&json!({ "email": "alice@example.com", "password": password }))
            .send()
            .await
    };

    let refused = start("other-secret").await;
    assert_eq!(refused.status, 400, "{}", refused.text());
    let mut answers = vec![refused.text()];

    let first = start("secret-password").await.json();
    let second = start("secret-password").await.json();
    let verify = async |challenge: &serde_json::Value, code: &str| {
        admin
            .post("/api/swile/connect/verify")
            .json(&json!({ "challengeId": challenge["challengeId"], "otpCode": code }))
            .send()
            .await
    };
    // Asking for another code replaces the first challenge.
    assert_eq!(verify(&first, "123456").await.status, 400);
    for wrong in ["111111", "000000"] {
        let answer = verify(&second, wrong).await;
        assert_eq!(answer.status, 400);
        assert!(answer.text().contains("did not accept this code"));
        answers.push(answer.text());
    }
    for secret in [
        "secret",
        "000000",
        "111111",
        "synthetic-verified",
        "a***@example.com",
    ] {
        assert!(
            answers.iter().all(|a| !a.contains(secret)),
            "{secret}: {answers:?}"
        );
    }
    let connected = verify(&second, "123456").await;
    assert_eq!(connected.status, 201, "{}", connected.text());
}

#[tokio::test]
async fn a_sync_drops_the_operations_swile_refused_on_any_page() {
    let mock = MockServer::start().await;
    let operation = |id: &str, status: &str| {
        json!({ "id": id, "date": "2025-12-10T12:00:00Z", "name": id,
                "amount": { "value": -4200 },
                "transactions": [{ "status": status, "amount": { "value": -4200 } }] })
    };
    let serve = async |first: Vec<Value>, older: Vec<Value>| {
        mock.reset().await;
        Mock::given(method("GET"))
            .and(path("/api/v3/user/operations"))
            .and(query_param_is_missing("before"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(
                    json!({ "pagination": { "before": "older" }, "operations": first }),
                ),
            )
            .mount(&mock)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v3/user/operations"))
            .and(query_param("before", "older"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "operations": older })))
            .mount(&mock)
            .await;
    };
    serve(
        vec![
            operation("declined", "CAPTURED"),
            operation("cancelled", "PENDING"),
        ],
        vec![
            operation("released", "AUTHORIZED"),
            operation("unknown", "CAPTURED"),
            operation("failed", "CAPTURED"),
        ],
    )
    .await;
    let app = TestApp::builder()
        .env("SWILE_API_URL", mock.uri())
        .env("SWILE_AUTH_URL", mock.uri())
        .env("SWILE_WALLETS_URL", mock.uri())
        .with_admin()
        .spawn()
        .await;
    app.clock.set(epoch());
    app.create_member("alice", "password-1234").await;
    let alice = app.login("alice", "password-1234").await;
    let connected = alice
        .post("/api/swile/connect")
        .json(&json!({ "token": SYNTHETIC_TOKEN }))
        .send()
        .await;
    assert_eq!(connected.status, 201, "{}", connected.text());
    assert_eq!(connected.json()["imported"], 5);

    serve(
        vec![
            operation("declined", "DECLINED"),
            operation("cancelled", "CANCELLED"),
        ],
        vec![
            operation("released", "RELEASED"),
            operation("unknown", "SOMETHING_NEW"),
            operation("failed", "FAILED"),
        ],
    )
    .await;
    for _ in 0..2 {
        let synced = alice.post("/api/swile/sync").send().await;
        assert_eq!(synced.status, 200, "{}", synced.text());
        assert_eq!(synced.json()["imported"], 0);
        assert_eq!(synced.json()["status"]["transactionCount"], 3);
        let left: Vec<String> =
            db::query_scalar("SELECT external_id FROM \"transaction\" ORDER BY external_id")
                .fetch_all(&app.state.db)
                .await
                .unwrap();
        assert_eq!(left, ["swile:failed", "swile:released", "swile:unknown"]);
    }
}

#[tokio::test]
async fn reconnecting_swile_reuses_the_account_the_member_kept() {
    let app = TestApp::with_admin().await;
    app.clock.set(epoch());
    app.create_member("alice", "password-1234").await;
    let alice = app.login("alice", "password-1234").await;
    let import = async || {
        let answer = alice
            .post("/api/swile/import")
            .json(&json!({ "content": "date;libelle;montant\n2025-12-09;Lunch;-9,00" }))
            .send()
            .await;
        assert!(answer.status.is_success(), "{}", answer.text());
        answer.json()["status"].clone()
    };
    let first = import().await;
    let gone = alice.delete("/api/swile/connection").send().await;
    assert_eq!(gone.status, 204, "{}", gone.text());

    let again = import().await;

    assert_eq!(again["accountId"], first["accountId"]);
    assert_eq!(again["transactionCount"], 1);
}
