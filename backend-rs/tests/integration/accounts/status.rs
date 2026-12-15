//! The life of an account: ACTIVE, INACTIVE, CLOSED or ARCHIVED.

use picsou::testing::{Client, Response, TestApp};
use serde_json::{Value, json};

use super::support::{PASSWORD, account, admin_member, d, ids, share, snapshot};

async fn set_status(client: &Client, id: i64, body: Value) -> Response {
    client
        .patch(&format!("/api/accounts/{id}"))
        .json(&body)
        .send()
        .await
}

async fn get(client: &Client, path: &str) -> Value {
    let r = client.get(path).send().await;
    assert_eq!(r.status, 200, "{path}: {}", r.text());
    r.json()
}

fn asset_ids(list: &Value) -> Vec<i64> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|a| a["accountId"].as_i64().unwrap())
        .collect()
}

fn amount(value: &Value) -> rust_decimal::Decimal {
    d(&value.to_string())
}

#[tokio::test]
async fn an_account_is_active_until_the_member_says_otherwise() {
    let app = TestApp::with_admin().await;
    let me = admin_member(&app).await;
    let id = account(&app, me, "Livret", "LIVRET_A", "10").await;
    let admin = app.login_admin().await;
    let listed = get(&admin, "/api/accounts").await;
    assert_eq!(listed[0]["status"], "ACTIVE");
    assert!(listed[0].get("closedAt").is_none());

    let closed = set_status(
        &admin,
        id,
        json!({"status": "CLOSED", "closedAt": "2026-01-10"}),
    )
    .await;
    assert_eq!(closed.status, 200, "{}", closed.text());
    assert_eq!(closed.json()["status"], "CLOSED");
    assert_eq!(closed.json()["closedAt"], "2026-01-10");

    // An edit that says nothing of the status keeps it; one that reopens drops the date.
    let edit = |extra: Value| {
        let mut body = json!({"name": "Renamed", "type": "LIVRET_A", "currency": "EUR",
            "currentBalance": 10, "isManual": true, "color": "#000000"});
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        admin.put(&format!("/api/accounts/{id}")).json(&body).send()
    };
    let kept = edit(json!({})).await;
    assert_eq!(kept.status, 200, "{}", kept.text());
    assert_eq!(kept.json()["closedAt"], "2026-01-10");
    let reopened = edit(json!({"status": "INACTIVE", "closedAt": "2026-01-10"})).await;
    assert_eq!(reopened.json()["status"], "INACTIVE");
    assert!(reopened.json().get("closedAt").is_none());

    let created = admin
        .post("/api/accounts")
        .json(
            &json!({"name": "Old", "type": "CHECKING", "currency": "EUR", "currentBalance": 0,
            "isManual": true, "color": "#000000", "status": "CLOSED", "closedAt": "2025-03-01"}),
        )
        .send()
        .await;
    assert_eq!(created.status, 201, "{}", created.text());
    assert_eq!(created.json()["closedAt"], "2025-03-01");
}

#[tokio::test]
async fn an_impossible_status_is_refused_and_another_member_cannot_set_one() {
    let app = TestApp::with_admin().await;
    let me = admin_member(&app).await;
    let id = account(&app, me, "Livret", "LIVRET_A", "10").await;
    let (_, bob_id) = app.create_member("bob", PASSWORD).await;
    let admin = app.login_admin().await;
    for (body, status) in [
        (json!({"status": "GONE"}), 400),
        (json!({}), 422),
        (json!({"status": "CLOSED", "closedAt": "2030-01-01"}), 422),
    ] {
        let r = set_status(&admin, id, body.clone()).await;
        assert_eq!(r.status.as_u16(), status, "{body}: {}", r.text());
    }
    super::support::exec(
        &app,
        &format!("UPDATE account SET opened_at = '2025-01-01' WHERE id = {id}"),
    )
    .await;
    let early = set_status(
        &admin,
        id,
        json!({"status": "CLOSED", "closedAt": "2024-12-31"}),
    )
    .await;
    assert_eq!(early.status, 400);

    // A co-holder reads the account; only its owner closes it.
    share(&app, id, me, "50").await;
    share(&app, id, bob_id, "50").await;
    let bob = app.login("bob", PASSWORD).await;
    let refused = set_status(&bob, id, json!({"status": "CLOSED"})).await;
    assert_eq!(refused.status, 404, "{}", refused.text());
    assert_eq!(get(&admin, "/api/accounts").await[0]["status"], "ACTIVE");
}

#[tokio::test]
async fn a_closed_account_leaves_the_distribution_and_keeps_its_history() {
    let app = TestApp::with_admin().await;
    let me = admin_member(&app).await;
    let open = account(&app, me, "Courant", "CHECKING", "1000").await;
    let paused = account(&app, me, "PEA", "PEA", "20").await;
    // The balance a bank stopped updating: it must not count once the account is closed.
    let closed = account(&app, me, "Ancien", "CHECKING", "300").await;
    let archived = account(&app, me, "Test", "CHECKING", "7000").await;
    for id in [open, closed, archived] {
        snapshot(&app, id, "2025-06-01", "300", "300").await;
        snapshot(&app, id, "2025-12-20", "400", "400").await;
    }
    snapshot(&app, open, "2026-01-05", "900", "900").await;
    let admin = app.login_admin().await;
    for (id, body) in [
        (paused, json!({"status": "INACTIVE"})),
        (
            closed,
            json!({"status": "CLOSED", "closedAt": "2026-01-01"}),
        ),
        (archived, json!({"status": "ARCHIVED"})),
    ] {
        let r = set_status(&admin, id, body).await;
        assert_eq!(r.status, 200, "{}", r.text());
    }

    let body = get(&admin, "/api/dashboard").await;
    assert_eq!(amount(&body["totalNetWorth"]), d("1020"), "{body}");
    assert_eq!(asset_ids(&body["distribution"]), [open, paused]);
    assert_eq!(asset_ids(&body["assets"]), [open, paused]);
    let history = body["netWorthHistory"].as_array().unwrap();
    let on = |date: &str| {
        let point = history.iter().find(|p| p["date"] == date);
        amount(&point.unwrap_or_else(|| panic!("no {date} in {body}"))["total"])
    };
    // Open and closed count before the closing, the archived one never does.
    assert_eq!(on("2025-06-01"), d("600"));
    assert_eq!(on("2025-12-20"), d("800"));
    assert_eq!(on("2026-01-05"), d("900"));
    assert_eq!(amount(&history.last().unwrap()["total"]), d("1020"));

    // Its own curve stays readable, and the list keeps it while an archived one has to be asked for.
    let own = get(
        &admin,
        &format!("/api/history?accountIds={closed}&months=12"),
    )
    .await;
    assert_eq!(amount(&own[0]["total"]), d("300"), "{own}");
    assert_eq!(
        ids(&get(&admin, "/api/accounts").await),
        [open, paused, closed]
    );
    assert_eq!(
        ids(&get(&admin, "/api/accounts?includeArchived=true").await),
        [open, paused, closed, archived]
    );
}
