use chrono::NaiveDate;
use picsou::ledger::accounts::NewAccount;
use picsou::ledger::model::{AccountType, NewTransaction};
use picsou::ledger::transactions;
use picsou::testing::{Client, TestApp, epoch};
use rust_decimal::Decimal;
use serde_json::Value;

use super::support::{account, d, day};

/// The clock is on 2026-01-15: three months back is 2025-10-15.
struct Ctx {
    app: TestApp,
    alice: i64,
    bob: i64,
    client: Client,
}

async fn ctx() -> Ctx {
    let app = TestApp::with_admin().await;
    let (_, alice) = app.create_member("alice", "password-1234").await;
    let (_, bob) = app.create_member("bob", "password-1234").await;
    let client = app.login("alice", "password-1234").await;
    Ctx {
        app,
        alice,
        bob,
        client,
    }
}

impl Ctx {
    /// An account of Alice, with what it holds today.
    async fn holds(&self, name: &str, kind: AccountType, balance: &str) -> i64 {
        let mut draft = NewAccount::new(self.alice, name, kind);
        draft.current_balance = d(balance);
        account(&self.app, draft).await.id
    }

    async fn record(&self, id: i64, date: &str, balance: &str, invested: &str) {
        picsou::db::query(
            "INSERT INTO balance_snapshot (account_id, date, balance, invested_amount, created_at, source) \
             VALUES ($1, $2, $3, $4, $5, 'DERIVED')",
        )
        .bind(id)
        .bind(day(date))
        .bind(d(balance))
        .bind(d(invested))
        .bind(epoch())
        .execute(&self.app.state.db)
        .await
        .unwrap();
    }

    async fn halve(&self, id: i64) {
        for member in [self.alice, self.bob] {
            picsou::db::query(
                "INSERT INTO account_ownership (account_id, member_id, share_percent, created_at, updated_at) \
                 VALUES ($1, $2, 50, $3, $3)",
            )
            .bind(id)
            .bind(member)
            .bind(epoch())
            .execute(&self.app.state.db)
            .await
            .unwrap();
        }
    }

    async fn set(&self, sql: &str, id: i64) {
        picsou::db::query(sql)
            .bind(id)
            .execute(&self.app.state.db)
            .await
            .unwrap();
    }

    async fn spend(&self, id: i64, date: &str, amount: &str) {
        let row = NewTransaction::new(id, day(date), "Row", d(amount));
        transactions::insert(&self.app.state.db, &row, epoch())
            .await
            .unwrap();
    }
}

async fn read(client: &Client, query: &str) -> Value {
    let r = client
        .get(&format!("/api/wealth/attribution?{query}"))
        .send()
        .await;
    assert_eq!(r.status, 200, "{query}: {}", r.text());
    let body = r.json();
    assert_eq!(
        amount(&body, "financialSavings")
            + amount(&body, "mortgagePrincipalPaid")
            + amount(&body, "marketAndPropertyEffect"),
        amount(&body, "totalDelta"),
        "the parts add up to the cent: {body}"
    );
    assert_eq!(
        amount(&body, "endNetWorth") - amount(&body, "startNetWorth"),
        amount(&body, "totalDelta")
    );
    assert_eq!(
        amount(&body, "liquidNetWorth") + amount(&body, "realEstateNetEquity"),
        amount(&body, "endNetWorth")
    );
    let buckets: Decimal = body["taxBuckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| amount(b, "amount"))
        .sum();
    assert_eq!(buckets, amount(&body, "endNetWorth"));
    body
}

fn amount(body: &Value, key: &str) -> Decimal {
    d(&body[key].to_string())
}

fn assert_amounts(body: &Value, expected: &[(&str, &str)]) {
    for (key, value) in expected {
        assert_eq!(amount(body, key), d(value), "{key} in {body}");
    }
}

#[tokio::test]
async fn the_net_worth_move_splits_to_the_cent_in_each_scope() {
    let c = ctx().await;
    let own = c.holds("Own", AccountType::Checking, "1500.55").await;
    c.record(own, "2025-10-01", "1000", "1000").await;
    let livret = c.holds("Livret", AccountType::LivretA, "5000").await;
    c.record(livret, "2025-10-10", "4000", "4000").await;
    let life = c.holds("Life", AccountType::AssuranceVie, "10900").await;
    c.set(
        "UPDATE account SET is_manual = FALSE, external_account_id = 'yomoni_life_1', \
         provider_invested_eur = 8500.10 WHERE id = $1",
        life,
    )
    .await;
    c.record(life, "2025-09-30", "10000", "8000").await;
    let house = c.holds("House", AccountType::RealEstate, "201000").await;
    c.record(house, "2025-01-01", "200000", "180000").await;
    let loan = c.holds("Home loan", AccountType::Loan, "1200").await;
    c.set(
        "INSERT INTO real_estate_metadata (account_id, member_id, purchase_price, purchase_date) \
         SELECT id, member_id, 180000, '2020-05-01' FROM account WHERE id = $1",
        house,
    )
    .await;
    // 1200 over 12 months at 0%: 800 owed in mid-October, 500 today.
    picsou::db::query(
        "INSERT INTO debt (account_id, member_id, linked_account_id, borrowed_amount, interest_rate, \
         start_date, end_date) VALUES ($1, $2, $3, 1200, 0, $4, $5)",
    )
    .bind(loan)
    .bind(c.alice)
    .bind(house)
    .bind(day("2025-06-10"))
    .bind(day("2026-06-10"))
    .execute(&c.app.state.db)
    .await
    .unwrap();
    for id in [livret, house, loan] {
        c.halve(id).await;
    }
    let vouchers = c.holds("Vouchers", AccountType::Checking, "99999").await;
    c.set(
        "UPDATE account SET exclude_from_net_worth = TRUE WHERE id = $1",
        vouchers,
    )
    .await;
    let archived = c.holds("Old", AccountType::Savings, "77777").await;
    c.set(
        "UPDATE account SET status = 'ARCHIVED' WHERE id = $1",
        archived,
    )
    .await;
    c.spend(own, "2025-12-05", "-300").await;
    c.spend(own, "2025-12-06", "1000").await;

    let me = read(&c.client, "period=3m&scope=me").await;
    assert_eq!(me["from"], "2025-10-15");
    assert_eq!(me["partialAccounts"], 0);
    assert_amounts(
        &me,
        &[
            ("startNetWorth", "112600"),
            ("endNetWorth", "115150.55"),
            ("totalDelta", "2550.55"),
            ("financialSavings", "1500.65"),
            ("mortgagePrincipalPaid", "150"),
            ("marketAndPropertyEffect", "899.90"),
            ("realEstateNetEquity", "100250"),
            ("liquidNetWorth", "14900.55"),
            ("cashReserve", "4000.55"),
            ("monthlyBurnRate", "300"),
            ("emergencyFundMonths", "13.3"),
            ("trailingAnnualExpenses", "3600"),
            ("trailingMonthlySavings", "700"),
        ],
    );
    assert_eq!(me["trailingMonths"], 1);
    let owed = &me["activeLoans"][0];
    assert_eq!(owed["name"], "Home loan");
    assert_eq!(owed["remainingMonths"], 5);
    assert_eq!(owed["linkedToProperty"], true);
    assert_amounts(
        owed,
        &[
            ("remainingBalance", "250"),
            ("monthlyPayment", "50"),
            ("sharePercent", "50"),
        ],
    );
    let life = &me["taxBuckets"][2];
    assert_eq!(life["kind"], "ASSURANCE_VIE");
    assert_amounts(
        life,
        &[
            ("amount", "10900"),
            ("latentGain", "2399.90"),
            ("taxRatePercent", "17.2"),
            ("latentTax", "412.78"),
        ],
    );

    let household = read(&c.client, "period=3m&scope=household").await;
    assert_amounts(
        &household,
        &[
            ("startNetWorth", "214200"),
            ("endNetWorth", "217900.55"),
            ("financialSavings", "2000.65"),
            ("mortgagePrincipalPaid", "300"),
            ("marketAndPropertyEffect", "1399.90"),
        ],
    );
    assert_amounts(
        &household["activeLoans"][0],
        &[("remainingBalance", "500"), ("monthlyPayment", "100")],
    );

    // Bob reads his half of the shared accounts, and none of Alice's own, even for the household.
    let bob = c.app.login("bob", "password-1234").await;
    let his = read(&bob, "period=3m").await;
    assert_amounts(
        &his,
        &[
            ("startNetWorth", "101600"),
            ("endNetWorth", "102750"),
            ("monthlyBurnRate", "0"),
        ],
    );
    assert!(his["emergencyFundMonths"].is_null());
    let his = read(&bob, "period=3m&scope=household").await;
    assert_amounts(&his, &[("endNetWorth", "205500")]);

    for period in ["1m", "6m", "1y", "ytd", "all"] {
        read(&c.client, &format!("period={period}&scope=household")).await;
    }
    for query in ["scope=joint", "period=2w"] {
        let r = c
            .client
            .get(&format!("/api/wealth/attribution?{query}"))
            .send()
            .await;
        assert_eq!(r.status, 400, "{query}");
    }
}

#[tokio::test]
async fn an_account_connected_during_the_period_is_no_saving_unless_it_was_opened_then() {
    let c = ctx().await;
    let late = c.holds("Late", AccountType::Savings, "150").await;
    c.record(late, "2025-12-01", "100", "100").await;
    let body = read(&c.client, "period=3m").await;
    assert_eq!(body["partialAccounts"], 1);
    assert_amounts(
        &body,
        &[("startNetWorth", "100"), ("financialSavings", "50")],
    );

    c.set(
        "UPDATE account SET opened_at = '2025-11-20' WHERE id = $1",
        late,
    )
    .await;
    let body = read(&c.client, "period=3m").await;
    assert_eq!(body["partialAccounts"], 0);
    assert_amounts(
        &body,
        &[("startNetWorth", "0"), ("financialSavings", "150")],
    );

    // Closed today: what it held went somewhere else.
    let closed: NaiveDate = day("2026-01-10");
    picsou::db::query(
        "UPDATE account SET status = 'CLOSED', closed_at = $2, opened_at = NULL WHERE id = $1",
    )
    .bind(late)
    .bind(closed)
    .execute(&c.app.state.db)
    .await
    .unwrap();
    let body = read(&c.client, "period=1m").await;
    assert_amounts(
        &body,
        &[
            ("startNetWorth", "100"),
            ("endNetWorth", "0"),
            ("financialSavings", "-100"),
        ],
    );
    let body = read(&c.client, "period=all&scope=me").await;
    assert_eq!(body["from"], "2025-12-01");
}

#[tokio::test]
async fn tax_buckets_apply_distinct_rates_for_cto_pea_and_assurance_vie() {
    let c = ctx().await;
    let cto = c.holds("CTO", AccountType::CompteTitres, "11000").await;
    picsou::db::query(
        "INSERT INTO account_holding (account_id, ticker, quantity, average_buy_in, current_price, \
         quote_currency, provider_value_eur, created_at, updated_at) \
         VALUES ($1, 'CW8.PA', 100, 100, 110, 'EUR', 11000, $2, $2)",
    )
    .bind(cto)
    .bind(epoch())
    .execute(&c.app.state.db)
    .await
    .unwrap();
    let pea = c.holds("PEA", AccountType::Pea, "21000").await;
    picsou::db::query(
        "INSERT INTO account_holding (account_id, ticker, quantity, average_buy_in, current_price, \
         quote_currency, provider_value_eur, created_at, updated_at) \
         VALUES ($1, 'EWLD.PA', 200, 100, 105, 'EUR', 21000, $2, $2)",
    )
    .bind(pea)
    .bind(epoch())
    .execute(&c.app.state.db)
    .await
    .unwrap();
    let av = c.holds("AV", AccountType::AssuranceVie, "31000").await;
    c.set(
        "UPDATE account SET is_manual = FALSE, external_account_id = 'yomoni_life_2', \
         provider_invested_eur = 30000 WHERE id = $1",
        av,
    )
    .await;
    c.holds("Livret A", AccountType::LivretA, "5000").await;

    let body = read(&c.client, "period=1m&scope=me").await;
    let buckets = body["taxBuckets"].as_array().unwrap();
    assert_eq!(buckets.len(), 4);

    assert_eq!(buckets[0]["kind"], "CTO");
    assert_amounts(
        &buckets[0],
        &[
            ("amount", "11000"),
            ("latentGain", "1000"),
            ("taxRatePercent", "31.4"),
            ("latentTax", "314"),
        ],
    );

    assert_eq!(buckets[1]["kind"], "PEA");
    assert_amounts(
        &buckets[1],
        &[
            ("amount", "21000"),
            ("latentGain", "1000"),
            ("taxRatePercent", "18.6"),
            ("latentTax", "186"),
        ],
    );

    assert_eq!(buckets[2]["kind"], "ASSURANCE_VIE");
    assert_amounts(
        &buckets[2],
        &[
            ("amount", "31000"),
            ("latentGain", "1000"),
            ("taxRatePercent", "17.2"),
            ("latentTax", "172"),
        ],
    );

    assert_eq!(buckets[3]["kind"], "TAX_FREE");
    assert_amounts(
        &buckets[3],
        &[
            ("amount", "5000"),
            ("latentGain", "0"),
            ("taxRatePercent", "0"),
            ("latentTax", "0"),
        ],
    );
}
