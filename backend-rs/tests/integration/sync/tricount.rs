//! Integration tests for the native Tricount connector (wiremocked bunq Tricount API).

use chrono::{DateTime, NaiveDate, Utc};
use picsou::db;
use picsou::ledger::accounts::{self, NewAccount};
use picsou::ledger::model::{AccountType, NewTransaction};
use picsou::ledger::transactions;
use picsou::testing::{Client, TestApp};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use wiremock::matchers::{header, method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::writer_free::{Slow, stays_writable_while};

const PUBLIC_KEY: &str = "SyntheticKey12345";

pub(super) fn d(s: &str) -> Decimal {
    s.parse().unwrap()
}

pub(super) fn day(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

pub(super) fn epoch() -> DateTime<Utc> {
    DateTime::from_timestamp(1_768_435_200, 0).unwrap()
}

pub(super) fn num(v: &Value) -> String {
    v.as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string())
}

pub(super) async fn mount_tricount_mocks(server: &MockServer, registry_body: Value) {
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

    // The joint scope counts all of what the partner paid (36.00), not the stored 18.00 share.
    let joint = alice.get("/api/cashflow?scope=joint").send().await.json();
    assert_eq!(d(&num(&joint["expense"])), d("36"), "{joint}");

    // The Tricount balance: paid less owed over every entry, the 55.00 reimbursement included.
    let couple = alice.get("/api/budget/couple-balance").send().await.json();
    let bridge = &couple["tricounts"][0];
    assert_eq!(bridge["title"], "Shared Household", "{couple}");
    assert_eq!(bridge["needsReview"], 2);
    assert!(bridge["lastSyncedAt"].is_string());
    // -18 + 7.50 + 12 + 14.25 + 20 - 55
    assert_eq!(d(&num(&bridge["balance"])), d("-19.25"), "{bridge}");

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

    // Verify settlement bank transfer was linked & neutralized (personal_share_percent = 0).
    let settle_share: Option<Decimal> =
        db::query_scalar("SELECT personal_share_percent FROM \"transaction\" WHERE id = $1")
            .bind(tx_settle.id)
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    assert_eq!(settle_share.unwrap().normalize(), Decimal::ZERO);

    let settle_linked: Option<i64> = db::query_scalar(
        "SELECT matched_transaction_id FROM tricount_entry \
         WHERE connection_id = $1 AND external_uuid = 'entry-balance-1'",
    )
    .bind(conn_id)
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    assert_eq!(settle_linked, Some(tx_settle.id));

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

#[tokio::test]
async fn tricount_settlement_auto_neutralization_and_breakdown_end_to_end() {
    let server = MockServer::start().await;
    // Mirror real Tricount bunq API order: newest-first (`all_registry_entry`).
    let registry_body = json!({
        "Response": [{
            "Registry": {
                "title": "Shared flat",
                "currency": "EUR",
                "memberships": [
                    { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                    { "RegistryMembershipUser": { "alias": { "display_name": "Robin" } } }
                ],
                "all_registry_entry": [
                    // 3rd settlement on 2026-12-10 with a bank tx manually locked (`personal_share_manual = true`)
                    {
                        "RegistryEntry": {
                            "uuid": "settle-locked",
                            "date": "2026-12-10 00:00:00.000000",
                            "type_transaction": "BALANCE",
                            "description": "Remboursement verrouille",
                            "amount": { "value": "-70.00", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipUser": { "alias": { "display_name": "Robin" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "-70.00", "currency": "EUR" } }
                            ]
                        }
                    },
                    // 2nd settlement (INCOMING Robin -> Alice, +344.28 EUR on 2026-12-04)
                    {
                        "RegistryEntry": {
                            "uuid": "settle-incoming-2",
                            "date": "2026-12-04 00:00:00.000000",
                            "type_transaction": "BALANCE",
                            "description": "Remboursement decembre",
                            "amount": { "value": "-344.28", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipUser": { "alias": { "display_name": "Robin" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "-344.28", "currency": "EUR" } }
                            ]
                        }
                    },
                    // Same-day expense BEFORE settle-incoming-2 (appears after it in newest-first API)
                    {
                        "RegistryEntry": {
                            "uuid": "p2-picnic",
                            "date": "2026-12-04 00:00:00.000000",
                            "type_transaction": "NORMAL",
                            "description": "Picnic",
                            "amount": { "value": "-151.00", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "-75.50", "currency": "EUR" } },
                                { "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Robin" } } }, "amount": { "value": "-75.50", "currency": "EUR" } }
                            ]
                        }
                    },
                    // 100% reimbursed (Alice paid 100 EUR entirely for Robin -> +100.00, 100%)
                    {
                        "RegistryEntry": {
                            "uuid": "p2-wedding-gift",
                            "date": "2026-12-02 00:00:00.000000",
                            "type_transaction": "NORMAL",
                            "description": "Wedding gift",
                            "amount": { "value": "-100.00", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "0.00", "currency": "EUR" } },
                                { "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Robin" } } }, "amount": { "value": "-100.00", "currency": "EUR" } }
                            ]
                        }
                    },
                    // Custom split (Alice paid 30 EUR, Robin owes 10 EUR -> +10.00, 33.33%)
                    {
                        "RegistryEntry": {
                            "uuid": "p2-custom-split",
                            "date": "2026-11-30 00:00:00.000000",
                            "type_transaction": "NORMAL",
                            "description": "Pharmacie custom",
                            "amount": { "value": "-30.00", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "-20.00", "currency": "EUR" } },
                                { "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Robin" } } }, "amount": { "value": "-10.00", "currency": "EUR" } }
                            ]
                        }
                    },
                    // Paid by Robin (264 EUR at 50% -> -132.00)
                    {
                        "RegistryEntry": {
                            "uuid": "p2-train-tickets",
                            "date": "2026-11-28 00:00:00.000000",
                            "type_transaction": "NORMAL",
                            "description": "Train tickets",
                            "amount": { "value": "-264.00", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipUser": { "alias": { "display_name": "Robin" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "-132.00", "currency": "EUR" } },
                                { "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Robin" } } }, "amount": { "value": "-132.00", "currency": "EUR" } }
                            ]
                        }
                    },
                    // INCOME received by Alice (40 EUR at 50% -> Alice owes Robin -20.00)
                    {
                        "RegistryEntry": {
                            "uuid": "p2-income-self",
                            "date": "2026-11-25 00:00:00.000000",
                            "type_transaction": "INCOME",
                            "description": "Caution rendue",
                            "amount": { "value": "40.00", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "20.00", "currency": "EUR" } },
                                { "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Robin" } } }, "amount": { "value": "20.00", "currency": "EUR" } }
                            ]
                        }
                    },
                    // INCOME received by Robin (20 EUR at 50% -> Robin owes Alice +10.00)
                    {
                        "RegistryEntry": {
                            "uuid": "p2-income-copayer",
                            "date": "2026-11-22 00:00:00.000000",
                            "type_transaction": "INCOME",
                            "description": "Avoir SNCF",
                            "amount": { "value": "20.00", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipUser": { "alias": { "display_name": "Robin" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "10.00", "currency": "EUR" } },
                                { "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Robin" } } }, "amount": { "value": "10.00", "currency": "EUR" } }
                            ]
                        }
                    },
                    // Dust settlement <= 0.05 EUR (must NOT split the period or match bank txs)
                    {
                        "RegistryEntry": {
                            "uuid": "settle-dust",
                            "date": "2026-11-20 00:00:00.000000",
                            "type_transaction": "BALANCE",
                            "description": "Arrondi",
                            "amount": { "value": "-0.02", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipUser": { "alias": { "display_name": "Robin" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "-0.02", "currency": "EUR" } }
                            ]
                        }
                    },
                    // 1st settlement (OUTGOING Alice -> Robin, -90.00 EUR on 2026-11-15)
                    {
                        "RegistryEntry": {
                            "uuid": "settle-outgoing-1",
                            "date": "2026-11-15 00:00:00.000000",
                            "type_transaction": "BALANCE",
                            "description": "Virement novembre",
                            "amount": { "value": "-90.00", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Robin" } } }, "amount": { "value": "-90.00", "currency": "EUR" } }
                            ]
                        }
                    },
                    // Period 1 expenses (before settle-outgoing-1)
                    {
                        "RegistryEntry": {
                            "uuid": "p1-hotel",
                            "date": "2026-11-12 00:00:00.000000",
                            "type_transaction": "NORMAL",
                            "description": "Hotel Weekend",
                            "amount": { "value": "-200.00", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipUser": { "alias": { "display_name": "Robin" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "-100.00", "currency": "EUR" } },
                                { "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Robin" } } }, "amount": { "value": "-100.00", "currency": "EUR" } }
                            ]
                        }
                    },
                    {
                        "RegistryEntry": {
                            "uuid": "p1-cafe",
                            "date": "2026-11-10 00:00:00.000000",
                            "type_transaction": "NORMAL",
                            "description": "Cafe",
                            "amount": { "value": "-20.00", "currency": "EUR" },
                            "membership_owned": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                            "allocations": [
                                { "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } }, "amount": { "value": "-10.00", "currency": "EUR" } },
                                { "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Robin" } } }, "amount": { "value": "-10.00", "currency": "EUR" } }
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
    let (_, _other_id) = app.create_member("other", "password-1234").await;
    let other = app.login("other", "password-1234").await;

    let mut bank_draft = NewAccount::new(alice_id, "BoursoBank", AccountType::Checking);
    bank_draft.current_balance = d("3000");
    let bank = accounts::insert(&app.state.db, &bank_draft, epoch())
        .await
        .unwrap();

    // Seed an EXPENSE category ("Shared with Robin") and a TRANSFER category ("Virement interne").
    let partage_cat_id: i64 = db::query_scalar(
        "INSERT INTO category (member_id, name, slug, kind, color, icon, sort_order, is_default, archived, created_at, updated_at) \
         VALUES ($1, 'Shared with Robin', 'shared-with-robin', 'EXPENSE', '#10b981', 'users', 1, false, false, $2, $2) RETURNING id",
    )
    .bind(alice_id)
    .bind(epoch())
    .fetch_one(&app.state.db)
    .await
    .unwrap();

    let transfer_cat_id: i64 = db::query_scalar(
        "INSERT INTO category (member_id, name, slug, kind, color, icon, sort_order, is_default, archived, created_at, updated_at) \
         VALUES ($1, 'Virement interne', 'virement-interne', 'TRANSFER', '#64748b', 'arrows-left-right', 2, true, false, $2, $2) RETURNING id",
    )
    .bind(alice_id)
    .bind(epoch())
    .fetch_one(&app.state.db)
    .await
    .unwrap();

    // Bank tx for Picnic (-151.00 on 2026-12-04)
    let tx_picnic = transactions::insert(
        &app.state.db,
        &NewTransaction::new(
            bank.id,
            day("2026-12-04"),
            "PAIEMENT CB 0412 PARIS PICNIC",
            d("-151.00"),
        ),
        epoch(),
    )
    .await
    .unwrap();

    // Outgoing settlement wire (-90.00 on 2026-11-16), currently mis-categorized in EXPENSE
    let mut tx_out = NewTransaction::new(
        bank.id,
        day("2026-11-16"),
        "VIR SEPA ROBIN TRICOUNT",
        d("-90.00"),
    );
    tx_out.category_id = Some(partage_cat_id);
    let tx_out = transactions::insert(&app.state.db, &tx_out, epoch())
        .await
        .unwrap();

    // Incoming settlement wire (+344.28 on 2026-12-05), currently mis-categorized in EXPENSE
    let mut tx_in = NewTransaction::new(
        bank.id,
        day("2026-12-05"),
        "VIR REMBOURSEMENT ROBIN",
        d("344.28"),
    );
    tx_in.category_id = Some(partage_cat_id);
    let tx_in = transactions::insert(&app.state.db, &tx_in, epoch())
        .await
        .unwrap();

    // Manually locked bank tx (+70.00 on 2026-12-10, personal_share_manual = true at 25%)
    let mut tx_locked =
        NewTransaction::new(bank.id, day("2026-12-10"), "VIR ROBIN TRICOUNT", d("70.00"));
    tx_locked.category_id = Some(partage_cat_id);
    let tx_locked = transactions::insert(&app.state.db, &tx_locked, epoch())
        .await
        .unwrap();
    db::query(
        "UPDATE \"transaction\" SET personal_share_percent = $2, personal_share_manual = true WHERE id = $1",
    )
    .bind(tx_locked.id)
    .bind(d("25"))
    .execute(&app.state.db)
    .await
    .unwrap();

    // Connect & sync.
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
    // 2 unlocked settlements neutralized (tx_out + tx_in); tx_locked untouched because personal_share_manual = true
    assert_eq!(summary["settlementsNeutralized"], 2);

    // 1. Verify BOTH incoming (+344.28) and outgoing (-90.00) bank wires were neutralized to 0% & TRANSFER.
    let (out_share, out_cat): (Option<Decimal>, Option<i64>) = db::query_as(
        "SELECT personal_share_percent, category_id FROM \"transaction\" WHERE id = $1",
    )
    .bind(tx_out.id)
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    assert_eq!(out_share.unwrap().normalize(), Decimal::ZERO);
    assert_eq!(out_cat, Some(transfer_cat_id));

    let (in_share, in_cat): (Option<Decimal>, Option<i64>) = db::query_as(
        "SELECT personal_share_percent, category_id FROM \"transaction\" WHERE id = $1",
    )
    .bind(tx_in.id)
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    assert_eq!(in_share.unwrap().normalize(), Decimal::ZERO);
    assert_eq!(in_cat, Some(transfer_cat_id));

    // Locked tx keeps its manual 25% share and original category.
    let (locked_share, locked_cat): (Option<Decimal>, Option<i64>) = db::query_as(
        "SELECT personal_share_percent, category_id FROM \"transaction\" WHERE id = $1",
    )
    .bind(tx_locked.id)
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    assert_eq!(locked_share.unwrap().normalize(), d("25"));
    assert_eq!(locked_cat, Some(partage_cat_id));

    // Fetch settlement entry IDs via GET /entries?status=SETTLEMENT
    let list_res = alice
        .get(&format!(
            "/api/tricount/connections/{conn_id}/entries?status=SETTLEMENT"
        ))
        .send()
        .await;
    assert_eq!(list_res.status, 200, "{}", list_res.text());
    let list_json = list_res.json();
    let settlements = list_json["entries"].as_array().unwrap();
    let s1 = settlements
        .iter()
        .find(|e| e["externalUuid"] == "settle-outgoing-1")
        .expect("settle-outgoing-1");
    let s2 = settlements
        .iter()
        .find(|e| e["externalUuid"] == "settle-incoming-2")
        .expect("settle-incoming-2");
    assert_eq!(s1["matchedTransaction"]["id"], tx_out.id);
    assert_eq!(s2["matchedTransaction"]["id"], tx_in.id);

    let s1_id = s1["id"].as_i64().unwrap();
    let s2_id = s2["id"].as_i64().unwrap();

    // 2. Breakdown for Settlement 1 (OUTGOING -90.00, first settlement -> periodStart = null)
    let b1_res = alice
        .get(&format!(
            "/api/tricount/{conn_id}/entries/{s1_id}/breakdown"
        ))
        .send()
        .await;
    assert_eq!(b1_res.status, 200, "{}", b1_res.text());
    let b1 = b1_res.json();
    assert_eq!(b1["settlement"]["direction"], "OUTGOING");
    assert_eq!(d(&num(&b1["settlement"]["amount"])), d("90"));
    assert_eq!(d(&num(&b1["settlement"]["signedAmount"])), d("-90"));
    assert_eq!(b1["settlement"]["matchedTransaction"]["id"], tx_out.id);
    assert!(b1["periodStart"].is_null());
    assert_eq!(b1["periodEnd"], "2026-11-15");
    assert_eq!(d(&num(&b1["totalCreditedToYou"])), d("10"));
    assert_eq!(d(&num(&b1["totalPaidByCopayer"])), d("100"));
    assert_eq!(d(&num(&b1["periodNet"])), d("-90"));
    assert_eq!(d(&num(&b1["carryoverDelta"])), d("0"));
    assert_eq!(b1["items"].as_array().unwrap().len(), 2);

    // 3. Breakdown for Settlement 2 (INCOMING +344.28, skips 0.02 dust settlement -> periodStart = 2026-11-15)
    let b2_res = alice
        .get(&format!(
            "/api/tricount/{conn_id}/entries/{s2_id}/breakdown"
        ))
        .send()
        .await;
    assert_eq!(b2_res.status, 200, "{}", b2_res.text());
    let b2 = b2_res.json();
    assert_eq!(b2["settlement"]["direction"], "INCOMING");
    assert_eq!(d(&num(&b2["settlement"]["amount"])), d("344.28"));
    assert_eq!(d(&num(&b2["settlement"]["signedAmount"])), d("344.28"));
    assert_eq!(b2["settlement"]["matchedTransaction"]["id"], tx_in.id);
    assert_eq!(b2["periodStart"], "2026-11-15");
    assert_eq!(b2["periodEnd"], "2026-12-04");
    // Credits: Picnic (+75.50) + Wedding gift (+100.00) + Pharmacie (+10.00) + Avoir SNCF (+10.00) = 195.50
    // Debits:  Trains (-132.00) + Caution rendue (-20.00) = 152.00
    // Net:     195.50 - 152.00 = 43.50
    // Carryover: 344.28 - 43.50 = 300.78
    assert_eq!(d(&num(&b2["totalCreditedToYou"])), d("195.5"));
    assert_eq!(d(&num(&b2["totalPaidByCopayer"])), d("152"));
    assert_eq!(d(&num(&b2["periodNet"])), d("43.5"));
    assert_eq!(d(&num(&b2["carryoverDelta"])), d("300.78"));

    let items = b2["items"].as_array().unwrap();
    assert_eq!(items.len(), 6);
    // Sorted by entryDate DESC -> Picnic (2026-12-04) is first and carries its linked bank tx.
    assert_eq!(items[0]["description"], "Picnic");
    assert_eq!(d(&num(&items[0]["sharePercent"])), d("50"));
    assert_eq!(d(&num(&items[0]["signedImpact"])), d("75.5"));
    assert_eq!(items[0]["direction"], "CREDITED_TO_YOU");
    assert_eq!(items[0]["matchedTransaction"]["id"], tx_picnic.id);

    let gift = items
        .iter()
        .find(|i| i["description"] == "Wedding gift")
        .unwrap();
    assert_eq!(d(&num(&gift["sharePercent"])), d("100"));
    assert_eq!(d(&num(&gift["signedImpact"])), d("100"));

    let custom = items
        .iter()
        .find(|i| i["description"] == "Pharmacie custom")
        .unwrap();
    assert_eq!(d(&num(&custom["sharePercent"])), d("33.33"));
    assert_eq!(d(&num(&custom["signedImpact"])), d("10"));

    let trains = items
        .iter()
        .find(|i| i["description"] == "Train tickets")
        .unwrap();
    assert_eq!(d(&num(&trains["sharePercent"])), d("50"));
    assert_eq!(d(&num(&trains["signedImpact"])), d("-132"));
    assert_eq!(trains["direction"], "PAID_BY_COPAYER");

    let income_self = items
        .iter()
        .find(|i| i["description"] == "Caution rendue")
        .unwrap();
    assert_eq!(d(&num(&income_self["signedImpact"])), d("-20"));
    assert_eq!(income_self["direction"], "PAID_BY_COPAYER");

    let income_copayer = items
        .iter()
        .find(|i| i["description"] == "Avoir SNCF")
        .unwrap();
    assert_eq!(d(&num(&income_copayer["signedImpact"])), d("10"));
    assert_eq!(income_copayer["direction"], "CREDITED_TO_YOU");

    // 4. Re-sync is idempotent: preserves settlement links and neutralizes 0 new rows.
    let resync = alice
        .post(&format!("/api/tricount/connections/{conn_id}/sync"))
        .send()
        .await;
    assert_eq!(resync.status, 200, "{}", resync.text());
    assert_eq!(resync.json()["settlementsNeutralized"], 0);

    // 5. Validation & member isolation on breakdown endpoint.
    let picnic_entry_id = items[0]["entryId"].as_i64().unwrap();
    assert_eq!(
        alice
            .get(&format!(
                "/api/tricount/{conn_id}/entries/{picnic_entry_id}/breakdown"
            ))
            .send()
            .await
            .status,
        400
    );
    assert_eq!(
        other
            .get(&format!(
                "/api/tricount/{conn_id}/entries/{s2_id}/breakdown"
            ))
            .send()
            .await
            .status,
        404
    );
}

/// Every entry is paid by Alice and split 50/50 with Partner.
fn half_shared_registry(entries: &[(&str, &str, &str, &str, &str)]) -> Value {
    let alice = json!({ "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } });
    let partner = json!({ "RegistryMembershipUser": { "alias": { "display_name": "Partner" } } });
    let rows: Vec<Value> = entries
        .iter()
        .map(|(uuid, date, description, total, half)| {
            json!({ "RegistryEntry": {
                "uuid": uuid,
                "date": format!("{date} 00:00:00.000000"),
                "type_transaction": "NORMAL",
                "description": description,
                "amount": { "value": format!("-{total}"), "currency": "EUR" },
                "membership_owned": alice,
                "allocations": [
                    { "membership": alice, "amount": { "value": format!("-{half}"), "currency": "EUR" } },
                    { "membership": partner, "amount": { "value": format!("-{half}"), "currency": "EUR" } }
                ]
            } })
        })
        .collect();
    json!({ "Response": [{ "Registry": {
        "title": "Meals",
        "currency": "EUR",
        "memberships": [alice, partner],
        "all_registry_entry": rows
    } }] })
}

async fn shares(app: &TestApp, ids: &[i64]) -> Vec<Option<String>> {
    let mut out = Vec::new();
    for id in ids {
        let share: Option<Decimal> =
            db::query_scalar("SELECT personal_share_percent FROM \"transaction\" WHERE id = $1")
                .bind(*id)
                .fetch_one(&app.state.db)
                .await
                .unwrap();
        out.push(share.map(|s| s.normalize().to_string()));
    }
    out
}

#[tokio::test]
async fn tricount_pass4_links_a_meal_voucher_and_its_bank_complement() {
    let server = MockServer::start().await;
    mount_tricount_mocks(
        &server,
        half_shared_registry(&[
            (
                "entry-deliveroo",
                "2026-01-10",
                "Deliveroo",
                "38.96",
                "19.48",
            ),
            ("entry-auchan", "2026-01-06", "Auchan", "109.82", "54.91"),
            // The bank debit of the same amount is a utility bill: never a complement.
            ("entry-sushi", "2025-12-20", "Sushi", "44.09", "22.045"),
            // Listed last, it still gets the 13.96 that matches it alone.
            ("entry-snack", "2026-01-12", "Boulangerie", "13.96", "6.98"),
        ]),
    )
    .await;
    let app = TestApp::builder()
        .env("TRICOUNT_API_URL", server.uri())
        .with_admin()
        .spawn()
        .await;
    app.clock.set(epoch());
    let (_, alice_id) = app.create_member("alice", "password-1234").await;
    let alice = app.login("alice", "password-1234").await;

    let mut swile = NewAccount::new(alice_id, "Swile", AccountType::Checking);
    swile.exclude_from_net_worth = true;
    let swile = accounts::insert(&app.state.db, &swile, epoch())
        .await
        .unwrap()
        .id;
    let bank = NewAccount::new(alice_id, "Bank", AccountType::Checking);
    let bank = accounts::insert(&app.state.db, &bank, epoch())
        .await
        .unwrap()
        .id;
    let mut ids = Vec::new();
    for (account, date, label, amount) in [
        (swile, "2026-01-10", "Deliveroo", "-25.00"),
        (bank, "2026-01-12", "PAIEMENT CB 1001 DELIVEROO", "-13.96"),
        (swile, "2026-01-06", "AUCHAN PARIS", "-25.00"),
        (bank, "2026-01-07", "PAIEMENT CB 0601 AUCHAN", "-84.82"),
        (swile, "2025-12-20", "SUSHI SHOP", "-25.00"),
        (bank, "2025-12-20", "PRLV SEPA EDF SUSHI", "-19.09"),
        (bank, "2026-01-12", "PAIEMENT CB 1201 BOULANGERIE", "-13.96"),
    ] {
        let tx = NewTransaction::new(account, day(date), label, d(amount));
        ids.push(
            transactions::insert(&app.state.db, &tx, epoch())
                .await
                .unwrap()
                .id,
        );
    }
    // A share the member typed on one leg is kept.
    db::query(
        "UPDATE \"transaction\" SET personal_share_percent = 80, personal_share_manual = true WHERE id = $1",
    )
    .bind(ids[3])
    .execute(&app.state.db)
    .await
    .unwrap();

    let created = alice
        .post("/api/tricount/connections")
        .json(&json!({ "urlOrKey": PUBLIC_KEY, "selfAlias": "Alice" }))
        .send()
        .await;
    assert_eq!(created.status, 201, "{}", created.text());
    let summary = created.json();
    let conn_id = summary["connection"]["id"].as_i64().unwrap();
    assert_eq!(
        (
            &summary["matchedExact"],
            &summary["matchedFuzzy"],
            &summary["needsReview"]
        ),
        (&json!(1), &json!(2), &json!(1))
    );
    let half = Some("50".to_owned());
    let expected = [
        half.clone(),
        half.clone(),
        half.clone(),
        Some("80".to_owned()),
        None,
        None,
        half.clone(),
    ];
    assert_eq!(shares(&app, &ids).await, expected);

    let entries = alice
        .get(&format!("/api/tricount/connections/{conn_id}/entries"))
        .send()
        .await
        .json();
    let entry = |uuid: &str| {
        entries["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["externalUuid"] == uuid)
            .unwrap()
            .clone()
    };
    let deliveroo = entry("entry-deliveroo");
    assert_eq!(deliveroo["matchStatus"], "MATCHED_FUZZY");
    assert_eq!(deliveroo["matchedTransaction"]["id"], ids[0]);
    assert_eq!(deliveroo["splitTransaction"]["id"], ids[1]);
    assert_eq!(entry("entry-sushi")["matchStatus"], "NEEDS_REVIEW");
    assert!(entry("entry-snack").get("splitTransaction").is_none());

    // The next sync weighs the pair as a whole, not the voucher against the full amount.
    let resync = alice
        .post(&format!("/api/tricount/connections/{conn_id}/sync"))
        .send()
        .await
        .json();
    assert_eq!(resync["matchedFuzzy"], 2);
    assert_eq!(resync["needsReview"], 1);
    assert_eq!(shares(&app, &ids).await, expected);

    // The bank leg is taken: another entry finds it by searching only, to share it.
    let sushi = entry("entry-sushi")["id"].as_i64().unwrap();
    let offered = alice
        .get(&format!(
            "/api/tricount/entries/{sushi}/candidates?q=deliveroo"
        ))
        .send()
        .await
        .json();
    for leg in offered.as_array().unwrap() {
        assert_eq!(leg["linkedTo"][0]["description"], "Deliveroo", "{offered}");
    }
    let suggested = alice
        .get(&format!("/api/tricount/entries/{sushi}/candidates"))
        .send()
        .await
        .json();
    for leg in suggested.as_array().unwrap() {
        assert!(leg.get("linkedTo").is_none(), "{suggested}");
    }

    // Unlinking frees both legs.
    let id = deliveroo["id"].as_i64().unwrap();
    let unlinked = alice
        .post(&format!("/api/tricount/entries/{id}/unlink"))
        .send()
        .await;
    assert_eq!(unlinked.status, 204, "{}", unlinked.text());
    assert_eq!(shares(&app, &ids[..2]).await, [None, None]);

    // The next sync does not make the pair again: the member refused it.
    alice
        .post(&format!("/api/tricount/connections/{conn_id}/sync"))
        .send()
        .await;
    assert_eq!(shares(&app, &ids[..2]).await, [None, None]);
    let manual = alice
        .post(&format!("/api/tricount/entries/{id}/match"))
        .json(&json!({ "transactionId": ids[1] }))
        .send()
        .await;
    assert_eq!(manual.status, 204, "{}", manual.text());
    assert_eq!(shares(&app, &ids[..2]).await, [None, Some("0".to_owned())]);
}

/// One registry entry between Alice and Partner: who paid (or received) it, and each one's part.
pub(super) fn shared_entry(
    [uuid, kind, payer, date]: [&str; 4],
    total: &str,
    [alice, partner]: [&str; 2],
) -> Value {
    let member =
        |name: &str| json!({ "RegistryMembershipNonUser": { "alias": { "display_name": name } } });
    json!({ "RegistryEntry": {
        "uuid": uuid,
        "date": format!("{date} 00:00:00.000000"),
        "type_transaction": kind,
        "description": uuid,
        "amount": { "value": total, "currency": "EUR" },
        "membership_owned": member(payer),
        "allocations": [
            { "membership": member("Alice"), "amount": { "value": alice, "currency": "EUR" } },
            { "membership": member("Partner"), "amount": { "value": partner, "currency": "EUR" } }
        ]
    } })
}

pub(super) fn registry_of(entries: Vec<Value>) -> Value {
    json!({ "Response": [{ "Registry": {
        "title": "Flat",
        "currency": "EUR",
        "memberships": [],
        "all_registry_entry": entries
    } }] })
}

/// Alice's bank account with these transactions (date, label, amount).
pub(super) async fn insert_bank_account(
    app: &TestApp,
    alice_id: i64,
    rows: &[(&str, &str, &str)],
) -> Vec<i64> {
    let bank = NewAccount::new(alice_id, "Bank", AccountType::Checking);
    let bank = accounts::insert(&app.state.db, &bank, epoch())
        .await
        .unwrap()
        .id;
    let mut ids = Vec::new();
    for (date, label, amount) in rows {
        let tx = NewTransaction::new(bank, day(date), *label, d(amount));
        ids.push(
            transactions::insert(&app.state.db, &tx, epoch())
                .await
                .unwrap()
                .id,
        );
    }
    ids
}

#[tokio::test]
async fn tricount_undoes_what_a_removed_or_edited_entry_did() {
    let keep = || {
        shared_entry(
            ["keep", "NORMAL", "Alice", "2026-01-05"],
            "-12.00",
            ["-6.00", "-6.00"],
        )
    };
    let server = MockServer::start().await;
    mount_tricount_mocks(
        &server,
        registry_of(vec![
            keep(),
            shared_entry(
                ["gone", "NORMAL", "Alice", "2026-01-06"],
                "-20.00",
                ["-10.00", "-10.00"],
            ),
            shared_entry(
                ["edited", "NORMAL", "Alice", "2026-01-07"],
                "-31.00",
                ["-15.50", "-15.50"],
            ),
            shared_entry(
                ["typed", "NORMAL", "Alice", "2026-01-08"],
                "-44.00",
                ["-22.00", "-22.00"],
            ),
            shared_entry(
                ["theirs", "NORMAL", "Partner", "2026-01-09"],
                "-36.00",
                ["-18.00", "-18.00"],
            ),
            shared_entry(
                ["refund", "BALANCE", "Partner", "2026-01-10"],
                "-55.00",
                ["-55.00", "0.00"],
            ),
        ]),
    )
    .await;
    let app = TestApp::builder()
        .env("TRICOUNT_API_URL", server.uri())
        .with_admin()
        .spawn()
        .await;
    app.clock.set(epoch());
    let (_, alice_id) = app.create_member("alice", "password-1234").await;
    let alice = app.login("alice", "password-1234").await;
    let ids = insert_bank_account(
        &app,
        alice_id,
        &[
            ("2026-01-05", "CB 1", "-12.00"),
            ("2026-01-06", "CB 2", "-20.00"),
            ("2026-01-07", "CB 3", "-31.00"),
            ("2026-01-08", "CB 4", "-44.00"),
            ("2026-01-10", "VIR PARTNER", "55.00"),
        ],
    )
    .await;
    db::query(
        "UPDATE \"transaction\" SET personal_share_percent = 80, personal_share_manual = true WHERE id = $1",
    )
    .bind(ids[3])
    .execute(&app.state.db)
    .await
    .unwrap();
    // A category the member chose stays, on a reimbursement too.
    let mut categories = Vec::new();
    for (slug, kind) in [("gifts", "INCOME"), ("virement-interne", "TRANSFER")] {
        let id: i64 = db::query_scalar(&format!(
            "INSERT INTO category (member_id, name, slug, kind, color, icon, sort_order, is_default, archived, created_at, updated_at) \
             VALUES ($1, '{slug}', '{slug}', '{kind}', '#64748b', 'tag', 1, false, false, $2, $2) RETURNING id",
        ))
        .bind(alice_id)
        .bind(epoch())
        .fetch_one(&app.state.db)
        .await
        .unwrap();
        categories.push(id);
    }
    db::query("UPDATE \"transaction\" SET category_id = $2, category_manual = true WHERE id = $1")
        .bind(ids[4])
        .bind(categories[0])
        .execute(&app.state.db)
        .await
        .unwrap();

    let created = alice
        .post("/api/tricount/connections")
        .json(&json!({ "urlOrKey": PUBLIC_KEY, "selfAlias": "Alice" }))
        .send()
        .await;
    assert_eq!(created.status, 201, "{}", created.text());
    let connection = created.json()["connection"].clone();
    let conn_id = connection["id"].as_i64().unwrap();
    let budget = connection["budgetAccountId"].as_i64().unwrap();
    let share = |s: &str| Some(s.to_owned());
    assert_eq!(
        shares(&app, &ids).await,
        [
            share("50"),
            share("50"),
            share("50"),
            share("80"),
            share("0")
        ]
    );
    let refund_category: Option<i64> =
        db::query_scalar("SELECT category_id FROM \"transaction\" WHERE id = $1")
            .bind(ids[4])
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    assert_eq!(refund_category, Some(categories[0]));
    let budget_rows = || async {
        transactions::find_by_account_newest_first(&app.state.db, budget)
            .await
            .unwrap()
            .len()
    };
    assert_eq!(budget_rows().await, 1);

    let sync = || async {
        let done = alice
            .post(&format!("/api/tricount/connections/{conn_id}/sync"))
            .send()
            .await;
        assert_eq!(done.status, 200, "{}", done.text());
    };
    let entry_count = || async {
        let list = alice
            .get(&format!("/api/tricount/connections/{conn_id}/entries"))
            .send()
            .await;
        list.json()["counts"]["all"].as_i64().unwrap()
    };

    // "edited" is now for Alice alone; the four others left the Tricount.
    server.reset().await;
    let edited = shared_entry(
        ["edited", "NORMAL", "Alice", "2026-01-07"],
        "-31.00",
        ["-31.00", "0.00"],
    );
    mount_tricount_mocks(&server, registry_of(vec![keep(), edited])).await;
    sync().await;
    let after = [share("50"), None, None, share("80"), None];
    assert_eq!(shares(&app, &ids).await, after);
    assert_eq!(budget_rows().await, 0);
    assert_eq!(entry_count().await, 2);

    // An answer without a single entry is no reason to undo everything.
    server.reset().await;
    mount_tricount_mocks(&server, registry_of(Vec::new())).await;
    sync().await;
    assert_eq!(shares(&app, &ids).await, after);
    assert_eq!(entry_count().await, 2);
}

#[tokio::test]
async fn tricount_income_is_a_credit_and_links_by_hand_are_checked() {
    let server = MockServer::start().await;
    mount_tricount_mocks(
        &server,
        registry_of(vec![
            shared_entry(
                ["received", "INCOME", "Alice", "2026-01-05"],
                "100.00",
                ["50.00", "50.00"],
            ),
            shared_entry(
                ["theirs", "INCOME", "Partner", "2026-01-06"],
                "20.00",
                ["10.00", "10.00"],
            ),
            shared_entry(
                ["open", "NORMAL", "Alice", "2026-01-07"],
                "-70.00",
                ["-35.00", "-35.00"],
            ),
        ]),
    )
    .await;
    let app = TestApp::builder()
        .env("TRICOUNT_API_URL", server.uri())
        .with_admin()
        .spawn()
        .await;
    app.clock.set(epoch());
    let (_, alice_id) = app.create_member("alice", "password-1234").await;
    let alice = app.login("alice", "password-1234").await;
    let ids = insert_bank_account(
        &app,
        alice_id,
        &[
            ("2026-01-05", "CB 1", "-100.00"),
            ("2026-01-05", "VIR 1", "100.00"),
            ("2026-01-01", "CB 2", "-90.00"),
        ],
    )
    .await;

    let created = alice
        .post("/api/tricount/connections")
        .json(&json!({ "urlOrKey": PUBLIC_KEY, "selfAlias": "Alice" }))
        .send()
        .await;
    assert_eq!(created.status, 201, "{}", created.text());
    let connection = created.json()["connection"].clone();
    let budget = connection["budgetAccountId"].as_i64().unwrap();
    let half = Some("50".to_owned());
    assert_eq!(shares(&app, &ids).await, [None, half.clone(), None]);
    let imported = transactions::find_by_account_newest_first(&app.state.db, budget)
        .await
        .unwrap();
    assert_eq!(imported.len(), 1);
    assert_eq!(imported[0].amount, d("10"));

    let list = alice
        .get(&format!(
            "/api/tricount/connections/{}/entries",
            connection["id"]
        ))
        .send()
        .await
        .json();
    let entries = list["entries"].as_array().unwrap();
    let post = |uuid: &str, action: &str, tx_id: i64| {
        let id = &entries.iter().find(|e| e["externalUuid"] == uuid).unwrap()["id"];
        let request = alice
            .post(&format!("/api/tricount/entries/{id}/{action}"))
            .json(&json!({ "transactionId": tx_id }));
        async move { request.send().await.status }
    };
    // Only the sync links a co-payer's entry.
    assert_eq!(post("theirs", "ignore", ids[2]).await, 400);
    assert_eq!(post("theirs", "match", ids[2]).await, 400);
    // An expense is no credit, an income no debit.
    assert_eq!(post("open", "match", ids[1]).await, 400);
    assert_eq!(post("received", "match", ids[2]).await, 400);
    assert_eq!(post("open", "match", ids[2]).await, 204);
    assert_eq!(
        shares(&app, &ids).await,
        [None, half, Some("61.1111".to_owned())]
    );
}

#[tokio::test]
async fn the_sync_gives_a_linked_transaction_to_no_second_entry() {
    let server = MockServer::start().await;
    mount_tricount_mocks(
        &server,
        half_shared_registry(&[
            ("first", "2026-01-05", "Cinema", "12.00", "6.00"),
            ("second", "2026-01-06", "Concert", "70.00", "35.00"),
        ]),
    )
    .await;
    let app = TestApp::builder()
        .env("TRICOUNT_API_URL", server.uri())
        .with_admin()
        .spawn()
        .await;
    app.clock.set(epoch());
    let (_, alice_id) = app.create_member("alice", "password-1234").await;
    let alice = app.login("alice", "password-1234").await;
    let ids = insert_bank_account(&app, alice_id, &[("2026-01-05", "CB 1", "-12.00")]).await;
    let created = alice
        .post("/api/tricount/connections")
        .json(&json!({ "urlOrKey": PUBLIC_KEY, "selfAlias": "Alice" }))
        .send()
        .await
        .json();
    let list = alice
        .get(&format!(
            "/api/tricount/connections/{}/entries?status=NEEDS_REVIEW",
            created["connection"]["id"]
        ))
        .send()
        .await
        .json();
    assert_eq!(list["entries"][0]["externalUuid"], "second");
    // The sync left it to the first entry.
    assert_eq!(shares(&app, &ids).await, [Some("50".to_owned())]);
    let taken = alice
        .post(&format!(
            "/api/tricount/entries/{}/match",
            list["entries"][0]["id"]
        ))
        .json(&json!({ "transactionId": ids[0] }))
        .send()
        .await;
    // By hand it can pay both: nothing of 12.00 is the member's once 41.00 is the partner's.
    assert_eq!(taken.status, 204, "{}", taken.text());
    assert_eq!(shares(&app, &ids).await, [Some("0".to_owned())]);
}

#[tokio::test]
async fn tricount_lists_amount_gaps_and_follows_a_correction() {
    let entry = |uuid, day, total: &str, half: &str| {
        shared_entry([uuid, "NORMAL", "Alice", day], total, [half, half])
    };
    let refund = || {
        shared_entry(
            ["refund", "INCOME", "Alice", "2026-01-08"],
            "10.00",
            ["5.00", "5.00"],
        )
    };
    let server = MockServer::start().await;
    mount_tricount_mocks(
        &server,
        registry_of(vec![
            entry("mistyped", "2026-01-05", "-11.90", "-5.95"),
            entry("typed", "2026-01-06", "-20.00", "-10.00"),
            entry("exact", "2026-01-07", "-31.00", "-15.50"),
            refund(),
        ]),
    )
    .await;
    let app = TestApp::builder()
        .env("TRICOUNT_API_URL", server.uri())
        .with_admin()
        .spawn()
        .await;
    app.clock.set(epoch());
    let (_, alice_id) = app.create_member("alice", "password-1234").await;
    let alice = app.login("alice", "password-1234").await;
    app.create_member("bob", "password-1234").await;
    let bob = app.login("bob", "password-1234").await;
    let ids = insert_bank_account(
        &app,
        alice_id,
        &[
            ("2026-01-05", "CB 1", "-11.19"),
            ("2026-01-06", "CB 2", "-18.00"),
            ("2026-01-07", "CB 3", "-31.00"),
            ("2026-01-08", "VIR 4", "8.00"),
        ],
    )
    .await;
    let created = alice
        .post("/api/tricount/connections")
        .json(&json!({ "urlOrKey": PUBLIC_KEY, "selfAlias": "Alice" }))
        .send()
        .await;
    assert_eq!(created.status, 201, "{}", created.text());
    let conn_id = created.json()["connection"]["id"].as_i64().unwrap();
    let path = format!("/api/tricount/connections/{conn_id}/entries?status=GAP");
    assert_eq!(bob.get(&path).send().await.status, 404);

    for (uuid, tx) in [("mistyped", ids[0]), ("typed", ids[1]), ("refund", ids[3])] {
        let entry: i64 = db::query_scalar("SELECT id FROM tricount_entry WHERE external_uuid = $1")
            .bind(uuid)
            .fetch_one(&app.state.db)
            .await
            .unwrap();
        let linked = alice
            .post(&format!("/api/tricount/entries/{entry}/match"))
            .json(&json!({ "transactionId": tx }))
            .send()
            .await;
        assert_eq!(linked.status, 204, "{uuid}: {}", linked.text());
    }
    let typed = alice
        .patch(&format!("/api/transactions/{}", ids[1]))
        .json(&json!({ "personalSharePercent": 80 }))
        .send()
        .await;
    assert_eq!(typed.status, 200, "{}", typed.text());

    let gaps = alice.get(&path).send().await.json();
    let rows: Vec<[String; 4]> = gaps["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let gap = &e["gap"];
            [
                e["externalUuid"].as_str().unwrap().to_owned(),
                num(&gap["bankAmount"]),
                num(&gap["amount"]),
                num(&gap["balanceImpact"]),
            ]
        })
        .collect();
    // An income recorded too high is owed to the co-payer: the impact changes sign.
    assert_eq!(
        rows,
        [
            ["refund", "8.00", "2.00", "-1.00"],
            ["typed", "18.00", "2.00", "1.00"],
            ["mistyped", "11.19", "0.71", "0.36"],
        ]
    );
    assert_eq!(gaps["counts"]["gaps"], 3);
    assert_eq!(gaps["counts"]["matched"], 4);
    assert_eq!(num(&gaps["gapSummary"]["amount"]), "4.71");
    assert_eq!(num(&gaps["gapSummary"]["balanceImpact"]), "0.36");

    // Corrected in Tricount: the amounts follow, and the share too unless the member typed it.
    server.reset().await;
    mount_tricount_mocks(
        &server,
        registry_of(vec![
            entry("mistyped", "2026-01-05", "-11.20", "-5.60"),
            entry("typed", "2026-01-06", "-18.00", "-9.00"),
            entry("exact", "2026-01-07", "-31.00", "-15.50"),
            refund(),
        ]),
    )
    .await;
    let synced = alice
        .post(&format!("/api/tricount/connections/{conn_id}/sync"))
        .send()
        .await;
    assert_eq!(synced.status, 200, "{}", synced.text());
    let share = |s: &str| Some(s.to_owned());
    assert_eq!(
        shares(&app, &ids[..3]).await,
        [share("49.9553"), share("80"), share("50")]
    );
    let gaps = alice.get(&path).send().await.json();
    assert_eq!(gaps["counts"]["gaps"], 1);
    assert_eq!(gaps["entries"][0]["externalUuid"], "refund");
    let all = alice
        .get(&path.replace("GAP", "MATCHED"))
        .send()
        .await
        .json();
    let mistyped = all["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["externalUuid"] == "mistyped")
        .unwrap();
    assert_eq!(d(&num(&mistyped["totalAmount"])), d("11.20"));
    assert_eq!(d(&num(&mistyped["selfShare"])), d("5.60"));
    assert!(mistyped.get("gap").is_none());
}

/// Alice, her connection to a registry of half-shared entries, and the ids of her bank transactions.
struct Linked {
    app: TestApp,
    alice: Client,
    conn_id: i64,
    ids: Vec<i64>,
    server: MockServer,
}

impl Linked {
    async fn new(entries: &[(&str, &str, &str, &str, &str)], bank: &[(&str, &str, &str)]) -> Self {
        let server = MockServer::start().await;
        mount_tricount_mocks(&server, half_shared_registry(entries)).await;
        let app = TestApp::builder()
            .env("TRICOUNT_API_URL", server.uri())
            .with_admin()
            .spawn()
            .await;
        app.clock.set(epoch());
        let (_, alice_id) = app.create_member("alice", "password-1234").await;
        let alice = app.login("alice", "password-1234").await;
        let ids = insert_bank_account(&app, alice_id, bank).await;
        let created = alice
            .post("/api/tricount/connections")
            .json(&json!({ "urlOrKey": PUBLIC_KEY, "selfAlias": "Alice" }))
            .send()
            .await;
        assert_eq!(created.status, 201, "{}", created.text());
        let conn_id = created.json()["connection"]["id"].as_i64().unwrap();
        Self {
            app,
            alice,
            conn_id,
            ids,
            server,
        }
    }

    async fn list(&self, status: &str) -> Value {
        let path = format!(
            "/api/tricount/connections/{}/entries?status={status}",
            self.conn_id
        );
        self.alice.get(&path).send().await.json()
    }

    async fn entry(&self, uuid: &str) -> Value {
        let list = self.list("ALL").await;
        let entries = list["entries"].as_array().unwrap();
        entries
            .iter()
            .find(|e| e["externalUuid"] == uuid)
            .unwrap()
            .clone()
    }

    async fn post(&self, entry: &Value, action: &str, body: Value) -> u16 {
        let path = format!("/api/tricount/entries/{}/{action}", entry["id"]);
        let answer = self.alice.post(&path).json(&body).send().await;
        answer.status.as_u16()
    }

    async fn sync(&self) {
        let path = format!("/api/tricount/connections/{}/sync", self.conn_id);
        let done = self.alice.post(&path).send().await;
        assert_eq!(done.status, 200, "{}", done.text());
    }

    async fn shares(&self) -> Vec<Option<String>> {
        shares(&self.app, &self.ids).await
    }
}

fn linked_ids(entry: &Value) -> Vec<i64> {
    let linked = entry["matchedTransactions"].as_array().unwrap();
    linked.iter().map(|t| t["id"].as_i64().unwrap()).collect()
}

fn share(s: &str) -> Option<String> {
    Some(s.to_owned())
}

#[tokio::test]
async fn a_second_transaction_completes_an_entry_linked_by_hand() {
    let t = Linked::new(
        &[("meal", "2026-01-10", "Sushi", "38.96", "19.48")],
        &[
            ("2026-01-10", "CB 1", "-25.00"),
            ("2026-01-11", "CB 2", "-38.00"),
            ("2026-01-11", "CB 3", "-13.96"),
        ],
    )
    .await;
    let meal = t.entry("meal").await;
    let only_first = json!({ "transactionId": t.ids[0] });
    assert_eq!(t.post(&meal, "match", only_first).await, 204);
    assert_eq!(t.shares().await, [share("22.08"), None, None]);
    let gaps = t.list("GAP").await;
    let summary = &gaps["gapSummary"];
    assert_eq!(num(&summary["amount"]), "13.96", "{summary}");
    assert_eq!(summary["tricountAboveBank"]["count"], 1);
    assert_eq!(num(&summary["tricountAboveBank"]["amount"]), "13.96");
    assert_eq!(summary["bankAboveTricount"]["count"], 0);

    // What is missing comes first, with the share the entry would then have.
    let path = format!("/api/tricount/entries/{}/candidates", meal["id"]);
    let offered = t.alice.get(&path).send().await.json();
    assert_eq!(offered[0]["transactionId"], t.ids[2], "{offered}");
    assert_eq!(num(&offered[0]["resultingPersonalSharePercent"]), "50");
    // Nothing chosen yet: the whole amount is looked for, the linked transaction offered again.
    let from_zero = format!("{path}?covered=0");
    let offered = t.alice.get(&from_zero).send().await.json();
    assert_eq!(offered[0]["transactionId"], t.ids[1], "{offered}");
    assert_eq!(offered.as_array().unwrap().len(), 3);
    for bad in ["-1", "abc"] {
        let refused = t.alice.get(&format!("{path}?covered={bad}")).send().await;
        assert_eq!(refused.status, 400, "{bad}");
    }

    // Links by hand used to flag their own share as typed: it still follows the new link.
    db::query("UPDATE \"transaction\" SET personal_share_manual = true WHERE id = $1")
        .bind(t.ids[0])
        .execute(&t.app.state.db)
        .await
        .unwrap();
    let complement = json!({ "transactionIds": [t.ids[2]] });
    assert_eq!(t.post(&meal, "transactions", complement).await, 204);
    let expected = [share("50"), None, share("50")];
    assert_eq!(t.shares().await, expected);
    assert_eq!(linked_ids(&t.entry("meal").await), [t.ids[0], t.ids[2]]);
    assert_eq!(t.list("GAP").await["counts"]["gaps"], 0);

    t.sync().await;
    assert_eq!(t.shares().await, expected);
    assert_eq!(linked_ids(&t.entry("meal").await), [t.ids[0], t.ids[2]]);
}

#[tokio::test]
async fn three_transactions_share_an_entry_and_one_can_be_taken_off() {
    let t = Linked::new(
        &[("order", "2026-01-10", "Parcel", "60.00", "30.00")],
        &[
            ("2026-01-10", "CB 1", "-30.00"),
            ("2026-01-11", "CB 2", "-20.00"),
            ("2026-01-12", "CB 3", "-10.00"),
            ("2026-01-12", "CB 4", "-40.00"),
        ],
    )
    .await;
    let order = t.entry("order").await;
    let three = json!({ "transactionIds": [t.ids[2], t.ids[0], t.ids[1], t.ids[0]] });
    assert_eq!(t.post(&order, "match", three).await, 204);
    let half = share("50");
    assert_eq!(
        t.shares().await,
        [half.clone(), half.clone(), half.clone(), None]
    );
    t.sync().await;
    let linked = t.entry("order").await;
    // The order of the member for the first two, kept by the sync.
    assert_eq!(linked_ids(&linked), [t.ids[2], t.ids[0], t.ids[1]]);
    assert_eq!(linked["matchedTransaction"]["id"], t.ids[2]);
    assert_eq!(linked["splitTransaction"]["id"], t.ids[0]);
    assert!(linked.get("gap").is_none());

    // Another member, a transaction that is not linked, an empty list: refused.
    t.app.create_member("bob", "password-1234").await;
    let bob = t.app.login("bob", "password-1234").await;
    let path = format!("/api/tricount/entries/{}/transactions", order["id"]);
    let of = |id: i64| format!("{path}/{id}");
    assert_eq!(bob.delete(&of(t.ids[0])).send().await.status, 404);
    let body = json!({ "transactionIds": [t.ids[3]] });
    assert_eq!(bob.post(&path).json(&body).send().await.status, 404);
    assert_eq!(t.alice.delete(&of(t.ids[3])).send().await.status, 404);
    let none = json!({ "transactionIds": [] });
    assert_eq!(t.post(&order, "match", none).await, 422);

    // The first one goes: 50.00 left, 30.00 of it for the partner.
    assert_eq!(t.alice.delete(&of(t.ids[2])).send().await.status, 204);
    assert_eq!(t.shares().await, [share("40"), share("40"), None, None]);
    assert_eq!(linked_ids(&t.entry("order").await), [t.ids[0], t.ids[1]]);

    // A typed share survives, whether the transaction is linked, weighed again or released.
    let typed = format!("/api/transactions/{}", t.ids[1]);
    let typed = t.alice.patch(&typed);
    let typed = typed
        .json(&json!({ "personalSharePercent": 80 }))
        .send()
        .await;
    assert_eq!(typed.status, 200, "{}", typed.text());
    let swap = json!({ "transactionIds": [t.ids[1], t.ids[3]] });
    assert_eq!(t.post(&order, "match", swap).await, 204);
    assert_eq!(t.shares().await, [None, share("80"), None, half]);
    assert_eq!(t.post(&order, "unlink", json!({})).await, 204);
    assert_eq!(t.shares().await, [None, share("80"), None, None]);
    assert_eq!(t.entry("order").await["matchStatus"], "NEEDS_REVIEW");
}

#[tokio::test]
async fn a_transaction_the_member_unlinked_is_never_matched_again_by_the_sync() {
    let t = Linked::new(
        &[("shop", "2026-01-10", "Picnic", "50.00", "25.00")],
        &[("2026-01-10", "CB PICNIC", "-50.00")],
    )
    .await;
    let shop = t.entry("shop").await;
    assert_eq!(shop["matchStatus"], "MATCHED_EXACT");
    assert_eq!(t.post(&shop, "unlink", json!({})).await, 204);
    for _ in 0..2 {
        t.sync().await;
        let shop = t.entry("shop").await;
        assert_eq!(shop["matchStatus"], "NEEDS_REVIEW");
        assert_eq!(shop["candidates"], json!([]));
        assert_eq!(t.shares().await, [None]);
    }
    // Still found by hand, and linking it forgets the refusal.
    let path = format!("/api/tricount/entries/{}/candidates", shop["id"]);
    let offered = t.alice.get(&path).send().await.json();
    assert_eq!(offered[0]["transactionId"], t.ids[0]);
    let link = json!({ "transactionId": t.ids[0] });
    assert_eq!(t.post(&shop, "match", link).await, 204);
    let refusals: i64 = db::query_scalar("SELECT COUNT(*) FROM tricount_entry_rejection")
        .fetch_one(&t.app.state.db)
        .await
        .unwrap();
    assert_eq!(refusals, 0);
    assert_eq!(t.shares().await, [share("50")]);
}

#[tokio::test]
async fn the_sync_leaves_transfers_direct_debits_and_withdrawals_to_the_member() {
    let t = Linked::new(
        &[
            ("switch", "2026-01-05", "Interrupteur", "13.00", "6.50"),
            ("water", "2026-01-06", "Eau", "41.00", "20.50"),
            ("camera", "2026-01-07", "Camera", "100.00", "50.00"),
            ("cafe", "2026-01-08", "Deliveroo", "39.00", "19.50"),
        ],
        &[
            ("2026-01-05", "VIR EAU - THOMAS", "-13.00"),
            ("2026-01-06", "PRLV SEPA EAU", "-41.00"),
            ("2026-01-07", "RETRAIT DAB 0701", "-100.00"),
            // Posted near the entry, bought seven days before it.
            ("2026-01-07", "PAIEMENT CB 0101 CAFE ETI", "-40.00"),
        ],
    )
    .await;
    let none = vec![None, None, None, None];
    assert_eq!(t.shares().await, none);
    assert_eq!(t.list("ALL").await["counts"]["needsReview"], 4);
    let switch = t.entry("switch").await;
    let link = json!({ "transactionId": t.ids[0] });
    assert_eq!(t.post(&switch, "match", link).await, 204);
    assert_eq!(t.shares().await[0], share("50"));
}

/// Makes the registry one that can be written to: entry `n` of `entries` has the id `n + 1`.
/// `fail` is the id of an entry Tricount refuses, with this status.
async fn writable(
    t: &Linked,
    entries: &[(&str, &str, &str, &str, &str)],
    fail: Option<(i64, u16)>,
) {
    let mut registry = half_shared_registry(entries);
    let root = &mut registry["Response"][0]["Registry"];
    root["id"] = json!(42);
    for (i, raw) in root["all_registry_entry"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        let entry = &mut raw["RegistryEntry"];
        entry["id"] = json!(i + 1);
        entry["status"] = json!("ACTIVE");
        entry["type"] = json!("MANUAL");
        entry["exchange_rate"] = json!("1");
        entry["category"] = json!("GROCERIES");
        entry["membership_owned"]["RegistryMembershipNonUser"]["uuid"] = json!("uuid-alice");
        for (allocation, (kind, uuid)) in entry["allocations"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .zip([
                ("RegistryMembershipNonUser", "uuid-alice"),
                ("RegistryMembershipUser", "uuid-partner"),
            ])
        {
            allocation["membership"][kind]["uuid"] = json!(uuid);
            allocation["type"] = json!("RATIO");
            allocation["share_ratio"] = json!(1);
        }
    }
    t.server.reset().await;
    mount_tricount_mocks(&t.server, registry).await;
    Mock::given(method("POST"))
        .and(path("/v1/user/9001/registry-synchronization"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "Response": [] })))
        .mount(&t.server)
        .await;
    if let Some((id, status)) = fail {
        Mock::given(method("PUT"))
            .and(path(format!(
                "/v1/user/9001/registry/42/registry-entry/{id}"
            )))
            .respond_with(ResponseTemplate::new(status))
            .mount(&t.server)
            .await;
    }
    Mock::given(method("PUT"))
        .and(path_regex(
            "^/v1/user/9001/registry/42/registry-entry/[0-9]+$",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "Response": [] })))
        .mount(&t.server)
        .await;
}

/// The requests Tricount got with this method, as (path, body).
async fn sent(t: &Linked, verb: &str) -> Vec<(String, Value)> {
    let all = t.server.received_requests().await.unwrap();
    all.iter()
        .filter(|r| r.method.as_str() == verb)
        .map(|r| {
            let body = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
            (r.url.path().to_owned(), body)
        })
        .collect()
}

#[tokio::test]
async fn an_expense_takes_the_amount_of_the_bank_in_tricount_and_in_picsou() {
    let entries = [("meal", "2026-01-10", "Sushi", "38.96", "19.48")];
    let bank = [
        ("2026-01-10", "CB 1", "-25.00"),
        ("2026-01-11", "CB 2", "-14.01"),
    ];
    let t = Linked::new(&entries, &bank).await;
    writable(&t, &entries, None).await;
    let meal = t.entry("meal").await;
    let apply = format!(
        "/api/tricount/{}/entries/{}/apply-bank-amount",
        t.conn_id, meal["id"]
    );

    // Nothing linked yet: refused without a call to Tricount.
    let refused = t.alice.post(&apply).send().await;
    assert_eq!(refused.status, 400, "{}", refused.text());
    assert!(t.server.received_requests().await.unwrap().is_empty());

    let both = json!({ "transactionIds": t.ids });
    assert_eq!(t.post(&meal, "match", both).await, 204);
    // The member typed the share of the second one: it stays theirs.
    db::query(
        "UPDATE \"transaction\" SET personal_share_percent = 80, personal_share_manual = true \
         WHERE id = $1",
    )
    .bind(t.ids[1])
    .execute(&t.app.state.db)
    .await
    .unwrap();

    // Another member sees neither the Tricount nor the entry.
    t.app.create_member("bob", "password-1234").await;
    let bob = t.app.login("bob", "password-1234").await;
    assert_eq!(bob.post(&apply).send().await.status, 404);
    assert!(t.server.received_requests().await.unwrap().is_empty());

    let done = t.alice.post(&apply).send().await;
    assert_eq!(done.status, 200, "{}", done.text());
    let done = done.json();
    let expected = [
        ("oldAmount", "38.96"),
        ("newAmount", "39.01"),
        ("oldSelfShare", "19.48"),
        ("newSelfShare", "19.51"),
        ("oldOtherShare", "19.48"),
        ("newOtherShare", "19.5"),
    ];
    assert_eq!(done["entryId"], meal["id"]);
    for (key, value) in expected {
        assert_eq!(num(&done[key]), value, "{key}: {done}");
    }

    let puts = sent(&t, "PUT").await;
    assert_eq!(puts.len(), 1);
    assert_eq!(puts[0].0, "/v1/user/9001/registry/42/registry-entry/1");
    let part = |uuid: &str, value: &str| {
        json!({
            "membership_uuid": uuid,
            "amount": { "currency": "EUR", "value": value },
            "type": "RATIO",
            "share_ratio": 1,
        })
    };
    assert_eq!(
        puts[0].1,
        json!({
            "description": "Sushi",
            "amount": { "currency": "EUR", "value": "-39.01" },
            "membership_uuid_owner": "uuid-alice",
            "allocations": [part("uuid-alice", "-19.51"), part("uuid-partner", "-19.50")],
            "type_transaction": "NORMAL",
            "status": "ACTIVE",
            "date": "2026-01-10 00:00:00.000000",
            "category": "GROCERIES",
        })
    );

    // Picsou follows at once, without a sync.
    assert_eq!(t.list("GAP").await["counts"]["gaps"], 0);
    assert_eq!(num(&t.entry("meal").await["totalAmount"]), "39.01");
    // 39.01 less the 19.50 of the partner.
    assert_eq!(t.shares().await, [share("50.0128"), share("80")]);
    assert_eq!(t.alice.post(&apply).send().await.status, 400);
    assert_eq!(sent(&t, "PUT").await.len(), 1);
}

#[tokio::test]
async fn an_expense_edited_in_tricount_since_the_last_sync_is_left_alone() {
    let entries = [("meal", "2026-01-10", "Sushi", "38.96", "19.48")];
    let t = Linked::new(&entries, &[("2026-01-10", "CB 1", "-25.00")]).await;
    let meal = t.entry("meal").await;
    let linked = json!({ "transactionIds": t.ids });
    assert_eq!(t.post(&meal, "match", linked).await, 204);
    writable(
        &t,
        &[("meal", "2026-01-10", "Sushi", "30.00", "15.00")],
        None,
    )
    .await;
    let apply = format!(
        "/api/tricount/{}/entries/{}/apply-bank-amount",
        t.conn_id, meal["id"]
    );
    let refused = t.alice.post(&apply).send().await;
    assert_eq!(refused.status, 400, "{}", refused.text());
    assert!(sent(&t, "PUT").await.is_empty());
    assert_eq!(num(&t.entry("meal").await["totalAmount"]), "38.96");
}

#[tokio::test]
async fn small_gaps_are_corrected_together_within_one_tricount_session() {
    let entries = [
        ("a", "2026-01-10", "Bakery", "10.00", "5.00"),
        ("b", "2026-01-10", "Cheese", "20.00", "10.00"),
        ("c", "2026-01-10", "Market", "30.00", "15.00"),
        ("d", "2026-01-10", "Furniture", "90.00", "45.00"),
    ];
    let bank = [
        ("2026-01-10", "CB 1", "-10.40"),
        ("2026-01-10", "CB 2", "-19.50"),
        ("2026-01-10", "CB 3", "-30.50"),
        ("2026-01-10", "CB 4", "-90.51"),
    ];
    let t = Linked::new(&entries, &bank).await;
    let mut ids = Vec::new();
    for ((uuid, ..), tx_id) in entries.iter().zip(&t.ids) {
        let entry = t.entry(uuid).await;
        let linked = json!({ "transactionIds": [tx_id] });
        assert_eq!(t.post(&entry, "match", linked).await, 204);
        ids.push(entry["id"].as_i64().unwrap());
    }
    writable(&t, &entries, Some((2, 500))).await;
    let path = format!("/api/tricount/{}/discrepancies/apply-bulk", t.conn_id);
    let bulk = |body: Value| t.alice.post(&path).json(&body).send();

    for bad in [
        json!({ "entryIds": [] }),
        json!({ "entryIds": vec![1; 101] }),
        json!({ "entryIds": ids, "maxDiffEur": 0 }),
    ] {
        assert_eq!(bulk(bad).await.status, 422);
    }
    // Nothing under the limit: Tricount is not called.
    let none = bulk(json!({ "entryIds": ids, "maxDiffEur": 0.05 }))
        .await
        .json();
    assert_eq!(none["failed"].as_array().unwrap().len(), 4, "{none}");
    assert!(t.server.received_requests().await.unwrap().is_empty());

    // The second one is refused by Tricount, the fourth is one cent over the limit, the last
    // does not exist.
    let asked: Vec<i64> = ids.iter().copied().chain([ids[0], 999_999]).collect();
    let (slow, waiting) = Slow::answering(ResponseTemplate::new(500));
    Mock::given(method("PUT"))
        .and(path_regex("/registry-entry/2$"))
        .respond_with(slow)
        .with_priority(1)
        .mount(&t.server)
        .await;
    let request = bulk(json!({ "entryIds": asked, "maxDiffEur": 0.5 }));
    let done = stays_writable_while(&t.app.state.db, &waiting, request).await;
    assert_eq!(done.status, 200, "{}", done.text());
    let done = done.json();
    let of = |key: &str| -> Vec<i64> {
        let rows = done[key].as_array().unwrap();
        rows.iter()
            .map(|r| r["entryId"].as_i64().unwrap())
            .collect()
    };
    assert_eq!(of("succeeded"), [ids[0], ids[2]], "{done}");
    assert_eq!(of("failed"), [ids[1], ids[3], 999_999], "{done}");
    assert!(done["failed"][0]["error"].as_str().unwrap().contains("500"));

    let opened: Vec<String> = sent(&t, "POST").await.into_iter().map(|(p, _)| p).collect();
    assert_eq!(
        opened,
        [
            "/v1/session-registry-installation",
            "/v1/user/9001/registry-synchronization"
        ]
    );
    assert_eq!(sent(&t, "PUT").await.len(), 3);
    for (uuid, total) in [("a", "10.4"), ("b", "20"), ("c", "30.5"), ("d", "90")] {
        assert_eq!(num(&t.entry(uuid).await["totalAmount"]), total, "{uuid}");
    }
}

#[tokio::test]
async fn a_batch_stops_when_tricount_asks_to_slow_down() {
    let entries = [
        ("a", "2026-01-10", "Bakery", "10.00", "5.00"),
        ("b", "2026-01-10", "Cheese", "20.00", "10.00"),
    ];
    let bank = [
        ("2026-01-10", "CB 1", "-10.40"),
        ("2026-01-10", "CB 2", "-19.50"),
    ];
    let t = Linked::new(&entries, &bank).await;
    let mut ids = Vec::new();
    for ((uuid, ..), tx_id) in entries.iter().zip(&t.ids) {
        let entry = t.entry(uuid).await;
        let linked = json!({ "transactionIds": [tx_id] });
        assert_eq!(t.post(&entry, "match", linked).await, 204);
        ids.push(entry["id"].clone());
    }
    writable(&t, &entries, Some((1, 429))).await;
    let path = format!("/api/tricount/{}/discrepancies/apply-bulk", t.conn_id);
    let done = t
        .alice
        .post(&path)
        .json(&json!({ "entryIds": ids }))
        .send()
        .await;
    assert_eq!(done.json()["failed"].as_array().unwrap().len(), 2);
    assert_eq!(sent(&t, "PUT").await.len(), 1);
}

#[tokio::test]
async fn a_partner_joins_the_household_tricount_without_ever_seeing_its_key() {
    let mock = MockServer::start().await;
    mount_tricount_mocks(&mock, sample_registry_payload()).await;
    let app = TestApp::builder()
        .env("TRICOUNT_API_URL", mock.uri())
        .with_admin()
        .spawn()
        .await;
    let (_, alice_id) = app.create_member("alice", "password-1234").await;
    let (_, bob_id) = app.create_member("bob", "password-1234").await;
    app.create_member("carol", "password-1234").await;
    let alice = app.login("alice", "password-1234").await;
    let bob = app.login("bob", "password-1234").await;
    let carol = app.login("carol", "password-1234").await;
    let connected = alice
        .post("/api/tricount/connections")
        .json(&json!({"urlOrKey": PUBLIC_KEY, "selfAlias": "Alice"}))
        .send()
        .await;
    assert_eq!(connected.status, 201, "{}", connected.text());
    let source = connected.json()["connection"]["id"].clone();

    let available = "/api/tricount/household-available";
    let join = async |client: &Client, alias: &str| {
        client
            .post("/api/tricount/join-household")
            .json(&json!({"sourceConnectionId": source, "selfAlias": alias}))
            .send()
            .await
    };
    // Sharing nothing with Alice, Bob is told nothing and joins nothing.
    assert_eq!(bob.get(available).send().await.json(), json!([]));
    assert_eq!(join(&bob, "Partner").await.status, 404);

    let joint = NewAccount::new(alice_id, "Joint", AccountType::Checking);
    let joint = accounts::insert(&app.state.db, &joint, epoch())
        .await
        .unwrap();
    for member_id in [alice_id, bob_id] {
        db::query(
            "INSERT INTO account_ownership (account_id, member_id, share_percent, created_at, \
             updated_at) VALUES ($1, $2, 50, $3, $3)",
        )
        .bind(joint.id)
        .bind(member_id)
        .bind(epoch())
        .execute(&app.state.db)
        .await
        .unwrap();
    }

    let offered = bob.get(available).send().await;
    assert_eq!(
        offered.json(),
        json!([{
            "sourceConnectionId": source, "title": "Shared Household", "currency": "EUR",
            "participants": ["Partner"]
        }])
    );
    assert_eq!(carol.get(available).send().await.json(), json!([]));
    assert_eq!(join(&carol, "Partner").await.status, 404);
    assert_eq!(join(&bob, "Alice").await.status, 400, "already somebody");
    assert_eq!(join(&bob, "Nobody").await.status, 400);

    let joined = join(&bob, " partner ").await;
    assert_eq!(joined.status, 201, "{}", joined.text());
    assert_eq!(joined.json()["connection"]["selfAlias"], "Partner");
    // The sync ran: what Alice paid is in.
    assert_ne!(joined.json()["coPayerImported"], 0, "{}", joined.text());
    assert_eq!(join(&bob, "Partner").await.status, 409);
    assert_eq!(bob.get(available).send().await.json(), json!([]));

    let connections = bob.get("/api/tricount/connections").send().await;
    let accounts = bob.get("/api/accounts").send().await;
    let budget_id = &joined.json()["connection"]["budgetAccountId"];
    let budget = accounts
        .json()
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == *budget_id)
        .cloned()
        .expect("budget account");
    assert_eq!(budget["excludeFromNetWorth"], true);
    for answer in [&offered, &joined, &connections, &accounts, &connected] {
        assert!(!answer.text().contains(PUBLIC_KEY), "{}", answer.text());
    }
    let stored: Vec<Option<String>> = db::query_scalar("SELECT external_account_id FROM account")
        .fetch_all(&app.state.db)
        .await
        .unwrap();
    assert!(stored.iter().flatten().all(|id| !id.contains(PUBLIC_KEY)));
}

async fn category_of(app: &TestApp, id: i64) -> Option<i64> {
    db::query_scalar("SELECT category_id FROM \"transaction\" WHERE id = $1")
        .bind(id)
        .fetch_one(&app.state.db)
        .await
        .unwrap()
}

async fn set_category(app: &TestApp, id: i64, category: i64) {
    db::query("UPDATE \"transaction\" SET category_id = $2 WHERE id = $1")
        .bind(id)
        .bind(category)
        .execute(&app.state.db)
        .await
        .unwrap();
}

async fn spent_in_january(client: &Client) -> Decimal {
    let body = client
        .get("/api/spending/by-category?period=CUSTOM&from=2026-01-01&to=2026-01-31")
        .send()
        .await
        .json();
    d(&num(&body["totalExpense"])).normalize()
}

#[tokio::test]
async fn tricount_counts_a_swile_charge_and_its_cancellation_as_their_net() {
    swile_complement_flow(false).await;
}

/// Rows read from a bank statement import are all flagged manual.
#[tokio::test]
async fn tricount_counts_an_imported_swile_charge_and_its_cancellation_as_their_net() {
    swile_complement_flow(true).await;
}

async fn swile_complement_flow(imported: bool) {
    const CHARGE: &str = "Transaction carte : Swile";
    let server = MockServer::start().await;
    mount_tricount_mocks(
        &server,
        half_shared_registry(&[("dinner", "2026-01-10", "Chez Test", "32.00", "16.00")]),
    )
    .await;
    let app = TestApp::builder()
        .env("TRICOUNT_API_URL", server.uri())
        .with_admin()
        .spawn()
        .await;
    app.clock.set(epoch());
    let (_, alice_id) = app.create_member("alice", "password-1234").await;
    let alice = app.login("alice", "password-1234").await;

    // As the bank writes them: a cancellation names its own day, after the charge's. The first
    // pair costs nothing.
    let bank = insert_bank_account(
        &app,
        alice_id,
        &[
            ("2026-01-07", CHARGE, "-50.00"),
            (
                "2026-01-08",
                "Annulation de la transaction carte du 08/01/2026 : Swile",
                "50.00",
            ),
            ("2026-01-10", CHARGE, "-50.00"),
            (
                "2026-01-12",
                "Annulation de la transaction carte du 12/01/2026 : Swile",
                "43.00",
            ),
        ],
    )
    .await;
    let (charge, refund) = (bank[2], bank[3]);
    let flag = "UPDATE \"transaction\" SET is_manual = $2 WHERE id = ANY($1)";
    db::query(flag)
        .bind(&bank)
        .bind(imported)
        .execute(&app.state.db)
        .await
        .unwrap();
    db::query(
        "UPDATE \"transaction\" SET personal_share_percent = 10, personal_share_manual = true \
         WHERE id = $1",
    )
    .bind(refund)
    .execute(&app.state.db)
    .await
    .unwrap();
    let mut swile = NewAccount::new(alice_id, "Swile", AccountType::Checking);
    swile.exclude_from_net_worth = true;
    let swile = accounts::insert(&app.state.db, &swile, epoch())
        .await
        .unwrap()
        .id;
    let tx = NewTransaction::new(swile, day("2026-01-10"), "Chez Test", d("-25.00"));
    let voucher = transactions::insert(&app.state.db, &tx, epoch())
        .await
        .unwrap()
        .id;

    let created = alice
        .post("/api/tricount/connections")
        .json(&json!({ "urlOrKey": PUBLIC_KEY, "selfAlias": "Alice" }))
        .send()
        .await;
    assert_eq!(created.status, 201, "{}", created.text());
    let connection = num(&created.json()["connection"]["id"]);

    // Suggested by the sync: the voucher part and the complement.
    let listing = format!("/api/tricount/connections/{connection}/entries");
    let entry = alice.get(&listing).send().await.json()["entries"][0].clone();
    assert_eq!(entry["matchStatus"], "MATCHED_FUZZY", "{entry}");
    let linked = entry["matchedTransactions"].as_array().unwrap();
    assert_eq!(linked.len(), 2, "{entry}");
    assert_eq!(num(&linked[1]["id"]), charge.to_string());
    assert_eq!(d(&num(&linked[1]["amount"])), d("-7"));
    assert_eq!(d(&num(&linked[1]["complement"]["chargeAmount"])), d("50"));
    assert_eq!(d(&num(&linked[1]["complement"]["refundAmount"])), d("43"));
    assert!(entry.get("gap").is_none_or(Value::is_null), "{entry}");
    let id = num(&entry["id"]);
    // 32.00 paid, 16.00 of it the partner's. The share the member typed stays.
    let half = Some("50".to_owned());
    assert_eq!(
        shares(&app, &[voucher, charge, refund]).await,
        [half.clone(), half, Some("10".to_owned())]
    );
    db::query("UPDATE \"transaction\" SET personal_share_manual = false WHERE id = $1")
        .bind(refund)
        .execute(&app.state.db)
        .await
        .unwrap();

    let candidates = format!("/api/tricount/entries/{id}/candidates");
    let offered = alice
        .get(&format!("{candidates}?covered=25"))
        .send()
        .await
        .json();
    let offered = offered.as_array().unwrap().clone();
    let ids: Vec<String> = offered.iter().map(|c| num(&c["transactionId"])).collect();
    // With `covered`, the linked voucher is listed too. One line for the pair, none for the one at zero.
    assert_eq!(ids, [charge.to_string(), voucher.to_string()]);
    assert_eq!(d(&num(&offered[0]["amount"])), d("-7"));

    // Unlinked, both rows are free, and the budget shows what the bank shows.
    let removed = alice
        .delete(&format!("/api/tricount/entries/{id}/transactions/{charge}"))
        .send()
        .await;
    assert_eq!(removed.status, 204, "{}", removed.text());
    let entry = alice.get(&listing).send().await.json()["entries"][0].clone();
    assert_eq!(entry["matchedTransactions"].as_array().unwrap().len(), 1);
    assert_eq!(shares(&app, &[charge, refund]).await, [None, None]);

    let groceries: i64 = db::query_scalar(
        "SELECT id FROM category WHERE member_id = $1 AND kind = 'EXPENSE'::category_kind \
         ORDER BY id LIMIT 1",
    )
    .bind(alice_id)
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    let transfer: i64 = db::query_scalar(
        "SELECT id FROM category WHERE member_id = $1 AND slug = 'virement-interne'",
    )
    .bind(alice_id)
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    set_category(&app, voucher, groceries).await;
    for row in &bank {
        set_category(&app, *row, transfer).await;
    }
    // The voucher part alone: 25.00 less the partner's 16.00. The bank rows are transfers.
    assert_eq!(spent_in_january(&alice).await, d("9"));

    // Linking the charge alone brings its cancellation.
    let linked = alice
        .post(&format!("/api/tricount/entries/{id}/match"))
        .json(&json!({ "transactionIds": [voucher, charge] }))
        .send()
        .await;
    assert_eq!(linked.status, 204, "{}", linked.text());
    assert_eq!(
        shares(&app, &[voucher, charge, refund]).await,
        vec![Some("50".to_owned()); 3]
    );
    assert_eq!(category_of(&app, charge).await, Some(groceries));
    assert_eq!(category_of(&app, refund).await, Some(transfer));
    // Half of 25.00 + 7.00, the complement once. The pair at zero stays neutral.
    assert_eq!(spent_in_january(&alice).await, d("16"));
    let original: (String, Decimal) =
        db::query_as("SELECT description, amount FROM \"transaction\" WHERE id = $1")
            .bind(charge)
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    assert_eq!((original.0.as_str(), original.1), (CHARGE, d("-50.00")));

    let refused = alice
        .post(&format!("/api/tricount/entries/{id}/transactions"))
        .json(&json!({ "transactionId": bank[0] }))
        .send()
        .await;
    assert_eq!(refused.status, 400, "a pair at zero paid nothing");

    // A charge linked alone before the pairs were read is completed by the next edit.
    db::query("DELETE FROM tricount_entry_transaction WHERE transaction_id = $1")
        .bind(refund)
        .execute(&app.state.db)
        .await
        .unwrap();
    let saved = alice
        .post(&format!("/api/tricount/entries/{id}/match"))
        .json(&json!({ "transactionIds": [voucher, charge] }))
        .send()
        .await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    assert_eq!(spent_in_january(&alice).await, d("16"));

    // A charge booked since, later than the linked one, takes nothing from the pair.
    let account: i64 = db::query_scalar("SELECT account_id FROM \"transaction\" WHERE id = $1")
        .bind(charge)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    let tx = NewTransaction::new(account, day("2026-01-12"), CHARGE, d("-50.00"));
    let later = transactions::insert(&app.state.db, &tx, epoch())
        .await
        .unwrap()
        .id;
    db::query(flag)
        .bind(vec![later])
        .bind(imported)
        .execute(&app.state.db)
        .await
        .unwrap();
    set_category(&app, later, transfer).await;
    assert_eq!(spent_in_january(&alice).await, d("16"));
    let saved = alice
        .post(&format!("/api/tricount/entries/{id}/match"))
        .json(&json!({ "transactionIds": [voucher, charge] }))
        .send()
        .await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    assert_eq!(shares(&app, &[later]).await, [None]);
    assert_eq!(spent_in_january(&alice).await, d("16"));

    // A second sync keeps the link; the unlink gives the transfer back.
    let synced = alice
        .post(&format!("/api/tricount/connections/{connection}/sync"))
        .send()
        .await;
    assert_eq!(synced.status, 200, "{}", synced.text());
    assert_eq!(spent_in_january(&alice).await, d("16"));
    // The purchase recategorized since: the charge still gets back what it had.
    set_category(&app, voucher, transfer).await;
    let unlinked = alice
        .post(&format!("/api/tricount/entries/{id}/unlink"))
        .send()
        .await;
    assert_eq!(unlinked.status, 204, "{}", unlinked.text());
    set_category(&app, voucher, groceries).await;
    assert_eq!(category_of(&app, charge).await, Some(transfer));
    assert_eq!(spent_in_january(&alice).await, d("25"));
}

#[tokio::test]
async fn tricount_complement_leaves_a_voucher_line_to_the_entry_it_pays_exactly() {
    let server = MockServer::start().await;
    mount_tricount_mocks(
        &server,
        half_shared_registry(&[
            ("larger", "2026-01-10", "Dinner", "32.00", "16.00"),
            ("exact", "2026-01-10", "Lunch", "25.00", "12.50"),
        ]),
    )
    .await;
    let app = TestApp::builder()
        .env("TRICOUNT_API_URL", server.uri())
        .with_admin()
        .spawn()
        .await;
    app.clock.set(epoch());
    let (_, alice_id) = app.create_member("alice", "password-1234").await;
    let alice = app.login("alice", "password-1234").await;
    insert_bank_account(
        &app,
        alice_id,
        &[
            ("2026-01-10", "Transaction carte : Swile", "-50.00"),
            (
                "2026-01-12",
                "Annulation de la transaction carte du 12/01/2026 : Swile",
                "43.00",
            ),
        ],
    )
    .await;
    let mut swile = NewAccount::new(alice_id, "Swile", AccountType::Checking);
    swile.exclude_from_net_worth = true;
    let swile = accounts::insert(&app.state.db, &swile, epoch())
        .await
        .unwrap()
        .id;
    let tx = NewTransaction::new(swile, day("2026-01-10"), "Chez Test", d("-25.00"));
    transactions::insert(&app.state.db, &tx, epoch())
        .await
        .unwrap();

    let created = alice
        .post("/api/tricount/connections")
        .json(&json!({ "urlOrKey": PUBLIC_KEY, "selfAlias": "Alice" }))
        .send()
        .await;
    assert_eq!(created.status, 201, "{}", created.text());
    let connection = num(&created.json()["connection"]["id"]);
    let listed = alice
        .get(&format!("/api/tricount/connections/{connection}/entries"))
        .send()
        .await
        .json();
    for entry in listed["entries"].as_array().unwrap() {
        let linked = entry["matchedTransactions"].as_array().unwrap().len();
        let expected = if entry["description"] == "Lunch" {
            1
        } else {
            0
        };
        assert_eq!(linked, expected, "{entry}");
    }
}

#[tokio::test]
async fn a_swile_refusal_removes_the_line_and_frees_the_entry_it_paid() {
    let t = Linked::new(
        &[
            ("solo", "2026-01-10", "Sushi", "38.96", "19.48"),
            ("two", "2026-01-06", "Auchan", "50.00", "25.00"),
            ("pair", "2026-01-20", "Auchan", "40.00", "20.00"),
        ],
        &[
            ("2026-01-07", "CB", "-30.00"),
            ("2026-01-20", "PAIEMENT CB AUCHAN", "-15.00"),
        ],
    )
    .await;
    let line = |id: &str, date: &str, cents: i64, status: &str| {
        json!({ "id": id, "date": date, "name": id, "amount": { "value": cents },
                "transactions": [{ "status": status, "amount": { "value": cents } }] })
    };
    let import = async |operations: Vec<Value>| {
        let content = Value::Array(operations).to_string();
        let answer = t
            .alice
            .post("/api/swile/import")
            .json(&json!({ "content": content }))
            .send()
            .await;
        assert!(answer.status.is_success(), "{}", answer.text());
        answer.json()["status"]["accountId"].as_i64().unwrap()
    };
    let account_id = import(vec![
        line("solo", "2026-01-10", -3896, "CAPTURED"),
        line("part", "2026-01-06", -2000, "CAPTURED"),
        line("free", "2026-01-02", -9900, "CAPTURED"),
        line("absent", "2026-01-02", -700, "CAPTURED"),
        line("auchan", "2026-01-20", -2500, "CAPTURED"),
    ])
    .await;
    let ids_of = async |account: i64| -> Vec<(i64, String)> {
        db::query_as(
            "SELECT id, external_id FROM \"transaction\" WHERE account_id = $1 \
             ORDER BY external_id",
        )
        .bind(account)
        .fetch_all(&t.app.state.db)
        .await
        .unwrap()
    };
    let part = ids_of(account_id).await[3].0;
    // A line typed by hand is never removed, whatever its id.
    let mut manual = NewTransaction::new(account_id, day("2026-01-02"), "Typed", d("-1.00"));
    manual.external_id = Some("swile:typed".to_owned());
    manual.is_manual = true;
    transactions::insert(&t.app.state.db, &manual, epoch())
        .await
        .unwrap();

    t.sync().await;
    assert_eq!(t.entry("solo").await["matchStatus"], "MATCHED_EXACT");
    let both = json!({ "transactionIds": [part, t.ids[0]] });
    assert_eq!(t.post(&t.entry("two").await, "match", both).await, 204);
    assert_eq!(t.shares().await, [share("50"), share("50")]);
    assert_eq!(t.entry("pair").await["matchStatus"], "MATCHED_FUZZY");

    let refusals = || {
        ["solo", "part", "free", "typed", "auchan"]
            .map(|id| line(id, "2026-01-10", -3896, "DECLINED"))
            .to_vec()
    };
    for _ in 0..2 {
        import(refusals()).await;
        let left: Vec<String> = ids_of(account_id).await.into_iter().map(|r| r.1).collect();
        assert_eq!(left, ["swile:absent", "swile:typed"]);
        let solo = t.entry("solo").await;
        assert_eq!(solo["matchStatus"], "NEEDS_REVIEW", "{solo}");
        assert!(linked_ids(&solo).is_empty(), "{solo}");
        let two = t.entry("two").await;
        assert_eq!(two["matchStatus"], "MATCHED_MANUAL", "{two}");
        assert_eq!(linked_ids(&two), [t.ids[0]]);
        assert_eq!(t.shares().await, [share("16.6667"), None]);
        let pair = t.entry("pair").await;
        assert_eq!(pair["matchStatus"], "NEEDS_REVIEW", "{pair}");
        assert!(linked_ids(&pair).is_empty(), "{pair}");
        let refused: i64 = db::query_scalar(
            "SELECT COUNT(*) FROM tricount_entry_rejection WHERE transaction_id = $1",
        )
        .bind(t.ids[1])
        .fetch_one(&t.app.state.db)
        .await
        .unwrap();
        assert_eq!(refused, 0);
    }
}

#[tokio::test]
async fn a_link_made_before_the_contradiction_rule_stays() {
    let t = Linked::new(
        &[("order", "2026-01-10", "Deliveroo", "30.00", "15.00")],
        &[("2026-01-10", "CB STEAM GAMES", "-30.00")],
    )
    .await;
    assert_eq!(t.entry("order").await["matchStatus"], "NEEDS_REVIEW");
    // What an earlier sync linked on the amount alone.
    let order = t.entry("order").await;
    let entry_id = order["id"].as_i64().unwrap();
    db::query(
        "INSERT INTO tricount_entry_transaction (entry_id, transaction_id, created_at) \
         VALUES ($1, $2, $3)",
    )
    .bind(entry_id)
    .bind(t.ids[0])
    .bind(epoch())
    .execute(&t.app.state.db)
    .await
    .unwrap();
    db::query(
        "UPDATE tricount_entry SET match_status = 'MATCHED_EXACT', matched_transaction_id = $2 \
         WHERE id = $1",
    )
    .bind(entry_id)
    .bind(t.ids[0])
    .execute(&t.app.state.db)
    .await
    .unwrap();
    t.sync().await;
    let order = t.entry("order").await;
    assert_eq!(order["matchStatus"], "MATCHED_EXACT", "{order}");
    assert_eq!(linked_ids(&order), [t.ids[0]]);
}
