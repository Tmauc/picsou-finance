//! Integration tests for the native Tricount connector (wiremocked bunq Tricount API).

use chrono::{DateTime, NaiveDate, Utc};
use picsou::db;
use picsou::ledger::accounts::{self, NewAccount};
use picsou::ledger::model::{AccountType, NewTransaction};
use picsou::ledger::transactions;
use picsou::testing::TestApp;
use rust_decimal::Decimal;
use serde_json::{Value, json};
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PUBLIC_KEY: &str = "SyntheticKey12345";

fn d(s: &str) -> Decimal {
    s.parse().unwrap()
}

fn day(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

fn epoch() -> DateTime<Utc> {
    DateTime::from_timestamp(1_768_435_200, 0).unwrap()
}

fn num(v: &Value) -> String {
    v.as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string())
}

async fn mount_tricount_mocks(server: &MockServer, registry_body: Value) {
    Mock::given(method("POST"))
        .and(path("/v1/session-registry-installation"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "Response": [
                { "Token": { "token": "synthetic-session-token" } },
                { "UserPerson": { "id": 9001 } }
            ]
        })))
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path("/v1/user/9001/registry"))
        .and(query_param("public_identifier_token", PUBLIC_KEY))
        .and(header(
            "X-Bunq-Client-Authentication",
            "synthetic-session-token",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(registry_body))
        .mount(server)
        .await;
}

fn sample_registry_payload() -> Value {
    json!({
        "Response": [{
            "Registry": {
                "title": "Shared Household",
                "currency": "EUR",
                "memberships": [
                    { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                    { "RegistryMembershipUser": { "alias": { "display_name": "Partner" } } }
                ],
                "all_registry_entry": [
                    // 1. Co-payer expense: Partner paid 36.00, Alice owes 18.00 -> imported to budget-only account
                    {
                        "RegistryEntry": {
                            "uuid": "entry-copayer-1",
                            "date": "2026-01-08 00:00:00.000000",
                            "type_transaction": "NORMAL",
                            "description": "Dinner Italian",
                            "amount": { "value": "-36.00", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipUser": { "alias": { "display_name": "Partner" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "-18.00", "currency": "EUR" } },
                                { "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Partner" } } }, "amount": { "value": "-18.00", "currency": "EUR" } }
                            ]
                        }
                    },
                    // 2. Pass 1 exact match: Alice paid 23.45, Partner owes 7.50 -> 68.0171%
                    {
                        "RegistryEntry": {
                            "uuid": "entry-exact-1",
                            "date": "2026-01-10 00:00:00.000000",
                            "type_transaction": "NORMAL",
                            "description": "Groceries Corner",
                            "amount": { "value": "-23.45", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "-15.95", "currency": "EUR" } },
                                { "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Partner" } } }, "amount": { "value": "-7.50", "currency": "EUR" } }
                            ]
                        }
                    },
                    // 3. Pass 2 fuzzy match (partial receipt): Alice logged 24.00 groceries (Partner owes 12.00) on 42.30 CB MONOPRIX
                    {
                        "RegistryEntry": {
                            "uuid": "entry-fuzzy-1",
                            "date": "2026-01-11 00:00:00.000000",
                            "type_transaction": "NORMAL",
                            "description": "Courses Monoprix",
                            "amount": { "value": "-24.00", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "-12.00", "currency": "EUR" } },
                                { "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Partner" } } }, "amount": { "value": "-12.00", "currency": "EUR" } }
                            ]
                        }
                    },
                    // 4. Pass 2 strict guardrail: Deliveroo paid outside bank (e.g. meal card) must NOT match Canal+ subscription!
                    {
                        "RegistryEntry": {
                            "uuid": "entry-guardrail-1",
                            "date": "2026-01-12 00:00:00.000000",
                            "type_transaction": "NORMAL",
                            "description": "Deliveroo Sushi",
                            "amount": { "value": "-28.50", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "-14.25", "currency": "EUR" } },
                                { "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Partner" } } }, "amount": { "value": "-14.25", "currency": "EUR" } }
                            ]
                        }
                    },
                    // 5. Pass 3 unmatched -> manual review candidate available
                    {
                        "RegistryEntry": {
                            "uuid": "entry-manual-1",
                            "date": "2026-01-13 00:00:00.000000",
                            "type_transaction": "NORMAL",
                            "description": "Gift Shared",
                            "amount": { "value": "-40.00", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "-20.00", "currency": "EUR" } },
                                { "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Partner" } } }, "amount": { "value": "-20.00", "currency": "EUR" } }
                            ]
                        }
                    },
                    // 6. BALANCE settlement entry -> neutralizes matching bank transfer
                    {
                        "RegistryEntry": {
                            "uuid": "entry-balance-1",
                            "date": "2026-01-14 00:00:00.000000",
                            "type_transaction": "BALANCE",
                            "description": "Reimbursement",
                            "amount": { "value": "-55.00", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipUser": { "alias": { "display_name": "Partner" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "-55.00", "currency": "EUR" } }
                            ]
                        }
                    }
                ]
            }
        }]
    })
}

#[tokio::test]
async fn tricount_full_lifecycle_3pass_matching_copayer_idempotence_and_settlements() {
    let mock = MockServer::start().await;
    mount_tricount_mocks(&mock, sample_registry_payload()).await;

    let app = TestApp::builder()
        .env("TRICOUNT_API_URL", mock.uri())
        .with_admin()
        .spawn()
        .await;
    let (_, alice_id) = app.create_member("alice", "password-1234").await;
    let alice = app.login("alice", "password-1234").await;
    let (_, _bob_id) = app.create_member("bob", "password-1234").await;
    let bob = app.login("bob", "password-1234").await;

    // 1. Preview accepts URL & rejects invalid host (SSRF guard).
    let bad_preview = alice
        .post("/api/tricount/preview")
        .json(&json!({ "urlOrKey": "https://evil.example/SyntheticKey12345" }))
        .send()
        .await;
    assert_eq!(bad_preview.status, 400, "{}", bad_preview.text());

    let preview_res = alice
        .post("/api/tricount/preview")
        .json(&json!({ "urlOrKey": format!("https://tricount.com/{PUBLIC_KEY}") }))
        .send()
        .await;
    assert_eq!(preview_res.status, 200, "{}", preview_res.text());
    let preview = preview_res.json();
    assert_eq!(preview["publicKey"], PUBLIC_KEY);
    assert_eq!(preview["title"], "Shared Household");
    assert_eq!(preview["currency"], "EUR");
    assert_eq!(preview["entryCount"], 6);
    assert_eq!(preview["members"], json!(["Alice", "Partner"]));

    // Seed personal checking account + categories + bank transactions.
    let mut personal_draft = NewAccount::new(alice_id, "Personal Bank", AccountType::Checking);
    personal_draft.current_balance = d("1000");
    let personal = accounts::insert(&app.state.db, &personal_draft, epoch())
        .await
        .unwrap();

    // Seed categories with slugs `courses` and `abonnements`.
    let courses_id: i64 = db::query_scalar(
        "INSERT INTO category (member_id, name, slug, kind, color, icon, sort_order, is_default, archived, created_at, updated_at) \
         VALUES ($1, 'Courses', 'courses', 'EXPENSE', '#22c55e', 'shopping-cart', 1, true, false, $2, $2) RETURNING id",
    )
    .bind(alice_id)
    .bind(epoch())
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    let abos_id: i64 = db::query_scalar(
        "INSERT INTO category (member_id, name, slug, kind, color, icon, sort_order, is_default, archived, created_at, updated_at) \
         VALUES ($1, 'Abonnements', 'abonnements', 'EXPENSE', '#ef4444', 'tv', 2, true, false, $2, $2) RETURNING id",
    )
    .bind(alice_id)
    .bind(epoch())
    .fetch_one(&app.state.db)
    .await
    .unwrap();

    // Bank tx for Pass 1 exact match (-23.45 on 2026-01-12, 2 days after entry)
    let mut tx_exact = NewTransaction::new(
        personal.id,
        day("2026-01-12"),
        "CB CORNER SHOP",
        d("-23.45"),
    );
    tx_exact.category_id = Some(courses_id);
    let tx_exact = transactions::insert(&app.state.db, &tx_exact, epoch())
        .await
        .unwrap();

    // Bank tx for Pass 2 fuzzy match (-42.30 CB MONOPRIX in `courses`)
    let mut tx_fuzzy =
        NewTransaction::new(personal.id, day("2026-01-11"), "CB MONOPRIX", d("-42.30"));
    tx_fuzzy.category_id = Some(courses_id);
    let tx_fuzzy = transactions::insert(&app.state.db, &tx_fuzzy, epoch())
        .await
        .unwrap();

    // Bank tx for subscription guardrail (-29.99 PRLV SEPA CANAL+ in `abonnements`)
    let mut tx_sub = NewTransaction::new(
        personal.id,
        day("2026-01-12"),
        "PRLV SEPA CANAL+",
        d("-29.99"),
    );
    tx_sub.category_id = Some(abos_id);
    let tx_sub = transactions::insert(&app.state.db, &tx_sub, epoch())
        .await
        .unwrap();

    // Bank tx candidate for Pass 3 manual review (-65.00 Boutique Cadeaux on 2026-01-13)
    let tx_gift = NewTransaction::new(
        personal.id,
        day("2026-01-13"),
        "BOUTIQUE CADEAUX",
        d("-65.00"),
    );
    let tx_gift = transactions::insert(&app.state.db, &tx_gift, epoch())
        .await
        .unwrap();

    // Bank transfer for BALANCE settlement (+55.00 on 2026-01-15)
    let tx_settle = NewTransaction::new(
        personal.id,
        day("2026-01-15"),
        "VIR REMBOURSEMENT",
        d("55.00"),
    );
    let tx_settle = transactions::insert(&app.state.db, &tx_settle, epoch())
        .await
        .unwrap();

    // 2. Connect & initial sync.
    let create_res = alice
        .post("/api/tricount/connections")
        .json(&json!({
            "urlOrKey": format!("https://tricount.com/{PUBLIC_KEY}"),
            "selfAlias": "Alice",
            "autoNeutralizeSettlements": true
        }))
        .send()
        .await;
    assert_eq!(create_res.status, 201, "{}", create_res.text());
    let summary = create_res.json();
    let conn_id = summary["connection"]["id"].as_i64().unwrap();
    let budget_account_id = summary["connection"]["budgetAccountId"].as_i64().unwrap();
    assert_eq!(summary["matchedExact"], 1);
    assert_eq!(summary["matchedFuzzy"], 1);
    assert_eq!(summary["coPayerImported"], 1);
    assert_eq!(summary["needsReview"], 2);
    assert_eq!(summary["settlementsNeutralized"], 1);

    // Budget account was created with exclude_from_net_worth = true.
    let budget_acct = accounts::get_or_throw(&app.state.db, budget_account_id, alice_id)
        .await
        .unwrap();
    assert!(budget_acct.exclude_from_net_worth);
    assert_eq!(budget_acct.name, "Tricount — Shared Household");

    // Verify Pass 1 exact personal share on tx_exact (23.45 - 7.50 = 15.95 -> 68.0171%).
    let exact_pct: Option<Decimal> =
        db::query_scalar("SELECT personal_share_percent FROM \"transaction\" WHERE id = $1")
            .bind(tx_exact.id)
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    assert_eq!(exact_pct.unwrap().normalize().to_string(), "68.0171");

    // Verify Pass 2 fuzzy personal share on tx_fuzzy (42.30 - 12.00 = 30.30 -> 71.6312%).
    let fuzzy_pct: Option<Decimal> =
        db::query_scalar("SELECT personal_share_percent FROM \"transaction\" WHERE id = $1")
            .bind(tx_fuzzy.id)
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    assert_eq!(fuzzy_pct.unwrap().normalize().to_string(), "71.6312");

    // Verify subscription Canal+ was NEVER touched!
    let sub_pct: Option<Decimal> =
        db::query_scalar("SELECT personal_share_percent FROM \"transaction\" WHERE id = $1")
            .bind(tx_sub.id)
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    assert!(
        sub_pct.is_none(),
        "Canal+ subscription must never be auto-matched"
    );

    // Verify settlement bank transfer was neutralized.
    let settle_neutral: bool =
        db::query_scalar("SELECT budget_neutral FROM \"transaction\" WHERE id = $1")
            .bind(tx_settle.id)
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    assert!(settle_neutral);

    // Verify co-payer transaction (-18.00) was imported into the budget-only account.
    let co_payer_txs = transactions::find_by_account_newest_first(&app.state.db, budget_account_id)
        .await
        .unwrap();
    assert_eq!(co_payer_txs.len(), 1);
    assert_eq!(co_payer_txs[0].amount, d("-18.00"));
    assert!(co_payer_txs[0].description.contains("Dinner Italian"));

    // 3. Review queue lists the 2 NEEDS_REVIEW items with candidates.
    let review_path = format!("/api/tricount/connections/{conn_id}/review");
    let review_res = alice.get(&review_path).send().await;
    assert_eq!(review_res.status, 200, "{}", review_res.text());
    let review = review_res.json();
    let review_items = review.as_array().unwrap();
    assert_eq!(review_items.len(), 2);

    let deliveroo = review_items
        .iter()
        .find(|i| i["externalUuid"] == "entry-guardrail-1")
        .expect("deliveroo in review");
    let gift = review_items
        .iter()
        .find(|i| i["externalUuid"] == "entry-manual-1")
        .expect("gift in review");
    assert!(
        gift["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["transactionId"] == tx_gift.id),
        "gift candidate should include BOUTIQUE CADEAUX"
    );

    // Ignore Deliveroo (paid outside bank) & manually link Gift to tx_gift.
    let ignore_path = format!(
        "/api/tricount/entries/{}/ignore",
        deliveroo["entryId"].as_i64().unwrap()
    );
    let ignore_res = alice.post(&ignore_path).send().await;
    assert_eq!(ignore_res.status, 204, "{}", ignore_res.text());

    let match_path = format!(
        "/api/tricount/entries/{}/match",
        gift["entryId"].as_i64().unwrap()
    );
    let match_res = alice
        .post(&match_path)
        .json(&json!({ "transactionId": tx_gift.id }))
        .send()
        .await;
    assert_eq!(match_res.status, 204, "{}", match_res.text());

    // Manual override on tx_exact (e.g. user edits personal share to 50% -> personal_share_manual = true).
    let patch_exact = format!("/api/transactions/{}", tx_exact.id);
    let patch_res = alice
        .patch(&patch_exact)
        .json(&json!({ "personalSharePercent": 50 }))
        .send()
        .await;
    assert_eq!(patch_res.status, 200, "{}", patch_res.text());

    // 4. Double sync is 100% idempotent and respects personal_share_manual + IGNORED + MATCHED_MANUAL!
    let sync_path = format!("/api/tricount/connections/{conn_id}/sync");
    let resync_res = alice.post(&sync_path).send().await;
    assert_eq!(resync_res.status, 200, "{}", resync_res.text());
    let resync = resync_res.json();
    assert_eq!(resync["connection"]["needsReviewCount"], 0);
    assert_eq!(resync["connection"]["coPayerImportedCount"], 1);
    assert_eq!(resync["connection"]["matchedCount"], 3);
    assert_eq!(resync["connection"]["ignoredCount"], 1);

    // Still only 1 co-payer transaction (no duplicates).
    assert_eq!(
        transactions::find_by_account_newest_first(&app.state.db, budget_account_id)
            .await
            .unwrap()
            .len(),
        1
    );

    // Manual personal_share_percent = 50 on tx_exact was NOT overwritten by re-sync!
    let exact_pct_after: Option<Decimal> =
        db::query_scalar("SELECT personal_share_percent FROM \"transaction\" WHERE id = $1")
            .bind(tx_exact.id)
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    assert_eq!(exact_pct_after.unwrap().normalize().to_string(), "50");

    // Verify net worth stays 1000 EUR (budget-only account excluded) while cashflow counts co-payer -18!
    let dash = alice.get("/api/dashboard").send().await.json();
    assert_eq!(d(&num(&dash["totalNetWorth"])), d("1000"));

    // 5. Member isolation: Bob cannot read or mutate Alice's Tricount.
    let bob_list = bob.get("/api/tricount/connections").send().await.json();
    assert_eq!(bob_list.as_array().unwrap().len(), 0);
    assert_eq!(bob.post(&sync_path).send().await.status, 404);
    assert_eq!(bob.get(&review_path).send().await.status, 404);

    // 6. Delete connection with deleteBudgetAccount=true soft-deletes the budget account.
    let del_path = format!("/api/tricount/connections/{conn_id}?deleteBudgetAccount=true");
    let del_res = alice.delete(&del_path).send().await;
    assert_eq!(del_res.status, 204, "{}", del_res.text());

    let remaining = alice.get("/api/tricount/connections").send().await.json();
    assert_eq!(remaining.as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn tricount_matches_embedded_cb_dates_and_exclude_from_net_worth_accounts_but_not_budget_account()
 {
    let server = MockServer::start().await;
    let registry_body = json!({
        "Response": [{
            "Registry": {
                "title": "Household Round 4",
                "currency": "EUR",
                "memberships": [
                    { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                    { "RegistryMembershipUser": { "alias": { "display_name": "Partner" } } }
                ],
                "all_registry_entry": [
                    // 1. Year-rollover CB date: 2025-12-31 vs posted 2026-01-06 (`PAIEMENT CB 3112`)
                    {
                        "RegistryEntry": {
                            "uuid": "entry-cb-rollover",
                            "date": "2025-12-31 00:00:00.000000",
                            "type_transaction": "NORMAL",
                            "description": "Diner Reveillon",
                            "amount": { "value": "-64.20", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "-32.10", "currency": "EUR" } },
                                { "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Partner" } } }, "amount": { "value": "-32.10", "currency": "EUR" } }
                            ]
                        }
                    },
                    // 2. Paid via exclude_from_net_worth meal card (Swile)
                    {
                        "RegistryEntry": {
                            "uuid": "entry-swile-lunch",
                            "date": "2026-01-05 00:00:00.000000",
                            "type_transaction": "NORMAL",
                            "description": "Picnic Dejeuner",
                            "amount": { "value": "-22.40", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "-11.20", "currency": "EUR" } },
                                { "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Partner" } } }, "amount": { "value": "-11.20", "currency": "EUR" } }
                            ]
                        }
                    },
                    // 3. Co-payer expense of exact same amount -19.50 -> must NEVER be self-matched back
                    {
                        "RegistryEntry": {
                            "uuid": "entry-copayer-only",
                            "date": "2026-01-09 00:00:00.000000",
                            "type_transaction": "NORMAL",
                            "description": "Boulangerie Partner",
                            "amount": { "value": "-39.00", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipUser": { "alias": { "display_name": "Partner" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "-19.50", "currency": "EUR" } },
                                { "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Partner" } } }, "amount": { "value": "-19.50", "currency": "EUR" } }
                            ]
                        }
                    },
                    // 4. Self-paid expense of 19.50 with NO bank tx -> must stay NEEDS_REVIEW (never match budget_account_id!)
                    {
                        "RegistryEntry": {
                            "uuid": "entry-self-unmatched",
                            "date": "2026-01-09 00:00:00.000000",
                            "type_transaction": "NORMAL",
                            "description": "Cash Bakery",
                            "amount": { "value": "-19.50", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "-9.75", "currency": "EUR" } },
                                { "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Partner" } } }, "amount": { "value": "-9.75", "currency": "EUR" } }
                            ]
                        }
                    }
                ]
            }
        }]
    });
    mount_tricount_mocks(&server, registry_body).await;

    let app = TestApp::builder()
        .env("TRICOUNT_API_URL", server.uri())
        .with_admin()
        .spawn()
        .await;
    app.clock.set(epoch());

    let (_, alice_id) = app.create_member("alice", "password-1234").await;
    let alice = app.login("alice", "password-1234").await;

    // 1. Personal bank account with delayed CB debit (`PAIEMENT CB 3112`)
    let mut bank_draft = NewAccount::new(alice_id, "Bank Checking", AccountType::Checking);
    bank_draft.current_balance = d("1000");
    let bank = accounts::insert(&app.state.db, &bank_draft, epoch())
        .await
        .unwrap();

    let mut tx_rollover = NewTransaction::new(
        bank.id,
        day("2026-01-06"),
        "PAIEMENT CB 3112 PARIS REVEILLON",
        d("-64.20"),
    );
    tx_rollover.external_id = Some("bank-cb-3112".to_owned());
    let tx_rollover = transactions::insert(&app.state.db, &tx_rollover, epoch())
        .await
        .unwrap();

    // 2. Budget-only meal card account (`exclude_from_net_worth = true`)
    let mut swile_draft =
        NewAccount::new(alice_id, "Swile (Titres-restaurant)", AccountType::Checking);
    swile_draft.current_balance = d("200");
    swile_draft.exclude_from_net_worth = true;
    let swile = accounts::insert(&app.state.db, &swile_draft, epoch())
        .await
        .unwrap();

    let mut tx_swile =
        NewTransaction::new(swile.id, day("2026-01-05"), "PICNIC DEJEUNER", d("-22.40"));
    tx_swile.external_id = Some("swile-op-1".to_owned());
    let tx_swile = transactions::insert(&app.state.db, &tx_swile, epoch())
        .await
        .unwrap();

    // Create & sync Tricount connection
    let created = alice
        .post("/api/tricount/connections")
        .json(&json!({
            "urlOrKey": PUBLIC_KEY,
            "selfAlias": "Alice",
            "autoNeutralizeSettlements": true
        }))
        .send()
        .await;
    assert_eq!(created.status, 201, "{}", created.text());
    let summary = created.json();
    let conn_id = summary["connection"]["id"].as_i64().unwrap();
    let budget_account_id = summary["connection"]["budgetAccountId"].as_i64().unwrap();

    // 2 matched (bank rollover + Swile exclude_from_net_worth), 1 co-payer imported, 1 needs review (did NOT self-match budget_account_id!)
    assert_eq!(summary["connection"]["matchedCount"], 2);
    assert_eq!(summary["connection"]["coPayerImportedCount"], 1);
    assert_eq!(summary["connection"]["needsReviewCount"], 1);

    // Both bank tx and Swile tx got weighted to 50%
    let rollover_pct: Option<Decimal> =
        db::query_scalar("SELECT personal_share_percent FROM \"transaction\" WHERE id = $1")
            .bind(tx_rollover.id)
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    assert_eq!(rollover_pct.unwrap().normalize().to_string(), "50");

    let swile_pct: Option<Decimal> =
        db::query_scalar("SELECT personal_share_percent FROM \"transaction\" WHERE id = $1")
            .bind(tx_swile.id)
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    assert_eq!(swile_pct.unwrap().normalize().to_string(), "50");

    // Re-syncing once budget_account_id ALREADY holds the -19.50 co-payer tx must STILL never match entry-self-unmatched against budget_account_id!
    let resync = alice
        .post(&format!("/api/tricount/connections/{conn_id}/sync"))
        .send()
        .await
        .json();
    assert_eq!(resync["connection"]["matchedCount"], 2);
    assert_eq!(resync["connection"]["needsReviewCount"], 1);

    // Sanity check: no self-paid entry ever matched a transaction inside budget_account_id.
    let self_matched_budget: i64 = db::query_scalar(
        "SELECT COUNT(*) FROM tricount_entry e \
         JOIN \"transaction\" t ON t.id = e.matched_transaction_id \
         WHERE e.connection_id = $1 AND t.account_id = $2 \
           AND e.match_status IN ('MATCHED_EXACT', 'MATCHED_FUZZY', 'MATCHED_MANUAL')",
    )
    .bind(conn_id)
    .bind(budget_account_id)
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    assert_eq!(self_matched_budget, 0);
}

#[tokio::test]
async fn tricount_entries_listing_unlink_remap_and_restore_work_end_to_end() {
    let server = MockServer::start().await;
    let registry_body = json!({
        "Response": [{
            "Registry": {
                "title": "Audit & Remap Test",
                "currency": "EUR",
                "memberships": [
                    { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                    { "RegistryMembershipUser": { "alias": { "display_name": "Partner" } } }
                ],
                "all_registry_entry": [
                    {
                        "RegistryEntry": {
                            "uuid": "entry-audit-1",
                            "date": "2026-01-10 00:00:00.000000",
                            "type_transaction": "NORMAL",
                            "description": "Picnic Courses",
                            "amount": { "value": "-50.00", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "-25.00", "currency": "EUR" } },
                                { "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Partner" } } }, "amount": { "value": "-25.00", "currency": "EUR" } }
                            ]
                        }
                    },
                    {
                        "RegistryEntry": {
                            "uuid": "entry-audit-2",
                            "date": "2026-01-12 00:00:00.000000",
                            "type_transaction": "NORMAL",
                            "description": "Unmatched Cash Expense",
                            "amount": { "value": "-15.00", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "-7.50", "currency": "EUR" } },
                                { "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Partner" } } }, "amount": { "value": "-7.50", "currency": "EUR" } }
                            ]
                        }
                    }
                ]
            }
        }]
    });
    mount_tricount_mocks(&server, registry_body).await;

    let app = TestApp::builder()
        .env("TRICOUNT_API_URL", server.uri())
        .with_admin()
        .spawn()
        .await;
    app.clock.set(epoch());

    let (_, alice_id) = app.create_member("alice", "password-1234").await;
    let alice = app.login("alice", "password-1234").await;
    let (_, _bob_id) = app.create_member("bob", "password-1234").await;
    let bob = app.login("bob", "password-1234").await;

    let mut bank_draft = NewAccount::new(alice_id, "Personal Bank", AccountType::Checking);
    bank_draft.current_balance = d("1000");
    let bank = accounts::insert(&app.state.db, &bank_draft, epoch())
        .await
        .unwrap();

    // Two bank transactions: tx1 auto-matches entry-audit-1, tx2 will be our remap target.
    let tx1 = transactions::insert(
        &app.state.db,
        &NewTransaction::new(bank.id, day("2026-01-10"), "CB PICNIC PARIS", d("-50.00")),
        epoch(),
    )
    .await
    .unwrap();
    let tx2 = transactions::insert(
        &app.state.db,
        &NewTransaction::new(
            bank.id,
            day("2026-01-11"),
            "CB AUCHAN COURSES",
            d("-100.00"),
        ),
        epoch(),
    )
    .await
    .unwrap();

    let created = alice
        .post("/api/tricount/connections")
        .json(&json!({
            "urlOrKey": PUBLIC_KEY,
            "selfAlias": "Alice",
            "autoNeutralizeSettlements": true
        }))
        .send()
        .await;
    assert_eq!(created.status, 201, "{}", created.text());
    let conn_id = created.json()["connection"]["id"].as_i64().unwrap();

    // 1. GET /entries?status=MATCHED returns the matched entry with linked bank transaction details.
    let matched_res = alice
        .get(&format!(
            "/api/tricount/connections/{conn_id}/entries?status=MATCHED&q=picnic"
        ))
        .send()
        .await;
    assert_eq!(matched_res.status, 200, "{}", matched_res.text());
    let matched_json = matched_res.json();
    assert_eq!(matched_json["counts"]["matched"], 1);
    assert_eq!(matched_json["counts"]["needsReview"], 1);
    let entries = matched_json["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    let entry1_id = entries[0]["id"].as_i64().unwrap();
    assert_eq!(entries[0]["matchStatus"], "MATCHED_EXACT");
    assert_eq!(entries[0]["matchedTransaction"]["id"], tx1.id);
    assert_eq!(
        entries[0]["matchedTransaction"]["accountName"],
        "Personal Bank"
    );
    assert_eq!(
        d(&num(
            &entries[0]["matchedTransaction"]["personalSharePercent"]
        )),
        d("50")
    );

    // 2. GET /entries/{entry1}/candidates?q=auchan finds tx2 for remapping!
    let cands_res = alice
        .get(&format!(
            "/api/tricount/entries/{entry1_id}/candidates?q=auchan"
        ))
        .send()
        .await;
    assert_eq!(cands_res.status, 200, "{}", cands_res.text());
    let cands = cands_res.json();
    assert_eq!(cands.as_array().unwrap().len(), 1);
    assert_eq!(cands[0]["transactionId"], tx2.id);

    // 3. Direct remap of entry1 from tx1 -> tx2 resets tx1 share to NULL and sets tx2 share to 75% (100 - 25 = 75).
    let remap_res = alice
        .post(&format!("/api/tricount/entries/{entry1_id}/match"))
        .json(&json!({ "transactionId": tx2.id }))
        .send()
        .await;
    assert_eq!(remap_res.status, 204, "{}", remap_res.text());

    let tx1_share: Option<Decimal> =
        db::query_scalar("SELECT personal_share_percent FROM \"transaction\" WHERE id = $1")
            .bind(tx1.id)
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    assert!(
        tx1_share.is_none(),
        "old tx1 share should be cleared on remap"
    );

    let tx2_share: Option<Decimal> =
        db::query_scalar("SELECT personal_share_percent FROM \"transaction\" WHERE id = $1")
            .bind(tx2.id)
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    assert_eq!(tx2_share.unwrap().normalize().to_string(), "75");

    // 4. Unlink entry1 -> returns to NEEDS_REVIEW and clears tx2's personal_share_percent!
    let unlink_res = alice
        .post(&format!("/api/tricount/entries/{entry1_id}/unlink"))
        .send()
        .await;
    assert_eq!(unlink_res.status, 204, "{}", unlink_res.text());

    let tx2_share_after: Option<Decimal> =
        db::query_scalar("SELECT personal_share_percent FROM \"transaction\" WHERE id = $1")
            .bind(tx2.id)
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    assert!(
        tx2_share_after.is_none(),
        "tx2 share should be cleared on unlink"
    );

    let after_unlink = alice
        .get(&format!(
            "/api/tricount/connections/{conn_id}/entries?status=NEEDS_REVIEW"
        ))
        .send()
        .await
        .json();
    assert_eq!(after_unlink["counts"]["matched"], 0);
    assert_eq!(after_unlink["counts"]["needsReview"], 2);

    // 5. Ignore entry1 then restore it via unlink -> back to NEEDS_REVIEW!
    assert_eq!(
        alice
            .post(&format!("/api/tricount/entries/{entry1_id}/ignore"))
            .send()
            .await
            .status,
        204
    );
    let ignored_list = alice
        .get(&format!(
            "/api/tricount/connections/{conn_id}/entries?status=IGNORED"
        ))
        .send()
        .await
        .json();
    assert_eq!(ignored_list["counts"]["ignored"], 1);
    assert_eq!(ignored_list["entries"].as_array().unwrap().len(), 1);

    assert_eq!(
        alice
            .post(&format!("/api/tricount/entries/{entry1_id}/unlink"))
            .send()
            .await
            .status,
        204
    );
    let restored = alice
        .get(&format!(
            "/api/tricount/connections/{conn_id}/entries?status=IGNORED"
        ))
        .send()
        .await
        .json();
    assert_eq!(restored["counts"]["ignored"], 0);
    assert_eq!(restored["counts"]["needsReview"], 2);

    // 6. Member isolation: Bob cannot list entries, fetch candidates, or unlink Alice's entries.
    assert_eq!(
        bob.get(&format!("/api/tricount/connections/{conn_id}/entries"))
            .send()
            .await
            .status,
        404
    );
    assert_eq!(
        bob.get(&format!("/api/tricount/entries/{entry1_id}/candidates"))
            .send()
            .await
            .status,
        404
    );
    assert_eq!(
        bob.post(&format!("/api/tricount/entries/{entry1_id}/unlink"))
            .send()
            .await
            .status,
        404
    );
}
