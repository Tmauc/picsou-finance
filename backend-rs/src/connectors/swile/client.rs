//! Standard HTTP client and JSON/CSV operation parsers for the native Swile connector.
//!
//! Strictly uses standard documented HTTP calls and user-supplied tokens or exports —
//! never attempts to bypass anti-bot, CAPTCHA, Cloudflare, or Passkey challenges.
//! Monetary values are parsed strictly into [`rust_decimal::Decimal`] (zero floats).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::Duration;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

const PAGE_SIZE: usize = 50;
/// States Swile's web app shows as failed, letters only: the only ones that remove a line already
/// imported. `canceled` is the other spelling.
const FAILED_STATUSES: &[&str] = &["declined", "cancelled", "canceled"];
/// Assumed variants: not imported, but never a reason to remove anything.
const ASSUMED_DEAD_STATUSES: &[&str] = &[
    "refused",
    "rejected",
    "failed",
    "expired",
    "abandoned",
    "aborted",
];
const MAX_PAGES: usize = 100;
/// Public OAuth identifier of Swile's own web login, served in its JavaScript. Not a secret.
const WEB_CLIENT_ID: &str = "533bf5c8dbd05ef18fd01e2bbbab3d7f69e3511dd08402862b5de63b9a238923";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwileOperation {
    /// Stable external identifier stored as `swile:<id>` in `transaction.external_id`.
    pub external_id: String,
    pub date: NaiveDate,
    pub description: String,
    pub merchant_name: Option<String>,
    /// Signed EUR amount: negative for merchant payments, positive for top-ups / refunds.
    pub amount: Decimal,
    pub currency: String,
    pub is_topup: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SwileFetchResult {
    pub operations: Vec<SwileOperation>,
    /// External ids of the operations Swile shows as failed: their imported lines are removed.
    pub refused: Vec<String>,
    /// How many operations and transactions of the answer carry each status word, for the log.
    pub operation_statuses: BTreeMap<String, usize>,
    pub transaction_statuses: BTreeMap<String, usize>,
    pub balance_eur: Option<Decimal>,
    /// The wallets behind the balance; None when they could not be read.
    pub wallets: Option<Vec<SwileWalletSummary>>,
}

/// One wallet of the balance.
#[serde_with::skip_serializing_none]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwileWalletSummary {
    pub id: String,
    pub label: Option<String>,
    /// Swile's own `type`: `meal_voucher`, `gift`…
    pub kind: String,
    pub gift_type: Option<String>,
    #[serde(with = "rust_decimal::serde::arbitrary_precision")]
    pub balance_eur: Decimal,
    pub currency: String,
    #[serde(default, with = "rust_decimal::serde::arbitrary_precision_option")]
    pub daily_available_eur: Option<Decimal>,
    pub expire_on: Option<NaiveDate>,
}

/// The wallets as `swile_connection.wallets_json` keeps them: amounts are strings there, so that no
/// reader takes one for a float.
pub fn stored_wallets(wallets: &[SwileWalletSummary]) -> serde_json::Result<String> {
    let mut rows = serde_json::to_value(wallets)?;
    for row in rows.as_array_mut().into_iter().flatten() {
        for key in ["balanceEur", "dailyAvailableEur"] {
            if let Some(amount) = row.get_mut(key) {
                *amount = Value::String(amount.to_string());
            }
        }
    }
    serde_json::to_string(&rows)
}

/// Session credentials serialized as JSON and encrypted with AES-256-GCM before DB storage.
/// Never logged or returned in API responses, hence no `Debug`.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwileStoredSession {
    pub access_token: Option<String>,
    pub cookie_header: Option<String>,
    pub refresh_token: Option<String>,
}

#[derive(Debug)]
pub enum SwileClientError {
    /// Authentication expired, revoked, or rejected (401).
    Unauthorized(String),
    /// Account requires Passkey, 2FA/OTP, or Swile returned an anti-bot/403 gate.
    AuthChallenge(String),
    /// Invalid user input or unparseable export payload.
    BadInput(String),
    /// Network or unexpected upstream failure.
    Upstream(String),
}

impl std::fmt::Display for SwileClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unauthorized(m)
            | Self::AuthChallenge(m)
            | Self::BadInput(m)
            | Self::Upstream(m) => f.write_str(m),
        }
    }
}

/// What Swile answered to a password login. Holds tokens, hence no `Debug`.
pub enum LoginOutcome {
    Session(SwileStoredSession),
    /// Swile sent a code, to give to [`SwileClient::verify_otp`].
    OtpRequired,
}

/// One HTTP identity: both steps of a login must go through the same instance, so that Swile sees
/// the same attempt and gets its cookies back.
pub struct SwileClient {
    http: reqwest::Client,
    api_base: String,
    auth_base: String,
    wallets_base: String,
    attempt_id: String,
}

impl SwileClient {
    pub fn new(
        api_base: impl Into<String>,
        auth_base: impl Into<String>,
        wallets_base: impl Into<String>,
    ) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent("Picsou/1.3 (Personal Finance Sync)")
            .cookie_store(true)
            .build()
            .unwrap_or_default();
        Self {
            http,
            api_base: api_base.into().trim_end_matches('/').to_owned(),
            auth_base: auth_base.into().trim_end_matches('/').to_owned(),
            wallets_base: wallets_base.into().trim_end_matches('/').to_owned(),
            attempt_id: uuid::Uuid::new_v4().to_string(),
        }
    }

    /// Classifies a user-supplied session token string into either an `Authorization: Bearer`
    /// token or a `Cookie` header without logging its contents.
    pub fn session_from_raw_token(raw: &str) -> Result<SwileStoredSession, SwileClientError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(SwileClientError::BadInput(
                "Session token must not be blank".to_owned(),
            ));
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("cookie:") {
            let cookie = trimmed[7..].trim().to_owned();
            if cookie.is_empty() {
                return Err(SwileClientError::BadInput(
                    "Cookie header must not be blank".to_owned(),
                ));
            }
            return Ok(SwileStoredSession {
                access_token: None,
                cookie_header: Some(cookie),
                refresh_token: None,
            });
        }
        if trimmed.contains('=') && trimmed.contains(';') {
            return Ok(SwileStoredSession {
                access_token: None,
                cookie_header: Some(trimmed.to_owned()),
                refresh_token: None,
            });
        }
        let bearer = trimmed
            .strip_prefix("Bearer ")
            .or_else(|| trimmed.strip_prefix("bearer "))
            .unwrap_or(trimmed)
            .trim()
            .to_owned();
        if bearer.is_empty() {
            return Err(SwileClientError::BadInput(
                "Bearer token must not be blank".to_owned(),
            ));
        }
        Ok(SwileStoredSession {
            access_token: Some(bearer),
            cookie_header: None,
            refresh_token: None,
        })
    }

    /// Standard OAuth2 password login against `auth_base/oauth/token`. An account without a saved
    /// device gets a code by e-mail: [`LoginOutcome::OtpRequired`], answered with [`Self::verify_otp`].
    /// Never attempts to bypass Passkey, CAPTCHA, or anti-bot gates: returns a clear
    /// [`SwileClientError::AuthChallenge`] advising a Session Token or JSON/CSV import instead.
    pub async fn login(
        &self,
        email: &str,
        password: &str,
    ) -> Result<LoginOutcome, SwileClientError> {
        self.request_token(password_grant(email, password)).await
    }

    /// Second step of [`Self::login`]: the same request with the code added, as Swile's web login
    /// does. The `verified-credentials` header of the first answer is not sent back: the web login
    /// ignores it there too.
    pub async fn verify_otp(
        &self,
        email: &str,
        password: &str,
        otp_code: &str,
    ) -> Result<LoginOutcome, SwileClientError> {
        let mut body = password_grant(email, password);
        body.insert("authentication_code".to_owned(), Value::from(otp_code));
        self.request_token(body).await
    }

    /// Trades a refresh token for a new session; keeps the old one when Swile does not rotate it.
    pub async fn refresh(
        &self,
        refresh_token: &str,
    ) -> Result<SwileStoredSession, SwileClientError> {
        let body = serde_json::Map::from_iter([
            ("grant_type".to_owned(), Value::from("refresh_token")),
            ("refresh_token".to_owned(), Value::from(refresh_token)),
        ]);
        match self.request_token(body).await? {
            LoginOutcome::Session(mut session) => {
                session
                    .refresh_token
                    .get_or_insert_with(|| refresh_token.to_owned());
                Ok(session)
            }
            LoginOutcome::OtpRequired => Err(SwileClientError::Unauthorized(
                "Swile session expired. Please reconnect.".to_owned(),
            )),
        }
    }

    async fn request_token(
        &self,
        mut body: serde_json::Map<String, Value>,
    ) -> Result<LoginOutcome, SwileClientError> {
        let with_code = body.contains_key("authentication_code");
        body.insert("client_id".to_owned(), Value::from(WEB_CLIENT_ID));
        let request = self
            .http
            .post(format!("{}/oauth/token", self.auth_base))
            .header("Accept", "application/json")
            .header("X-Swile-Platform", "web")
            .header("X-Swile-Signin-Attempt-Id", &self.attempt_id);
        let resp = request.json(&body).send().await.map_err(|e| {
            SwileClientError::Upstream(format!("Swile auth request failed: {}", e.without_url()))
        })?;

        let status = resp.status();
        let header_names: Vec<String> = resp.headers().keys().map(ToString::to_string).collect();
        let is_html = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.to_ascii_lowercase().contains("text/html"));
        let text = resp.text().await.unwrap_or_default();
        let parsed: Option<Value> = serde_json::from_str(&text).ok();

        // Names and short codes only: the other values hold tokens and personal data.
        tracing::info!(
            status = status.as_u16(),
            with_code,
            error = parsed.as_ref().and_then(|body| short_code(body, "error")),
            channel = parsed.as_ref().and_then(|body| short_code(body, "channel")),
            headers = ?header_names,
            json_keys = ?parsed.as_ref().map(json_keys),
            "Swile auth response"
        );

        let Some(parsed) = parsed.filter(|_| !is_html) else {
            return Err(SwileClientError::AuthChallenge(
                "Swile blocked direct password login (Passkey or anti-bot challenge). Paste a session token or import a JSON/CSV export instead."
                    .to_owned(),
            ));
        };
        classify_token_response(status.as_u16(), &parsed)
    }

    /// Fetches the operations from `neobank-api.swile.co`, then the balance of the wallets, using the
    /// stored session token or cookie.
    pub async fn fetch_operations(
        &self,
        session: &SwileStoredSession,
    ) -> Result<SwileFetchResult, SwileClientError> {
        let mut all_ops = Vec::new();
        let mut refused = Vec::new();
        let mut operation_statuses = BTreeMap::new();
        let mut transaction_statuses = BTreeMap::new();
        let mut seen_external_ids: HashSet<String> = HashSet::new();
        let mut seen_cursors: HashSet<String> = HashSet::new();
        let mut balance_eur: Option<Decimal> = None;
        let mut next_page: Option<NextPage> = None;
        let mut pages_fetched: usize = 0;

        for page in 0..MAX_PAGES {
            let url = match next_page.as_ref() {
                None => format!("{}/api/v3/user/operations?per={PAGE_SIZE}", self.api_base),
                Some(NextPage::Before(cursor)) => format!(
                    "{}/api/v3/user/operations?per={PAGE_SIZE}&before={}",
                    self.api_base,
                    percent_encoding::utf8_percent_encode(
                        cursor,
                        percent_encoding::NON_ALPHANUMERIC,
                    )
                ),
                Some(NextPage::DirectUrl(direct)) => direct.clone(),
            };

            let mut req = self.http.get(&url).header("Accept", "application/json");
            if let Some(token) = session.access_token.as_deref() {
                req = req.bearer_auth(token);
            }
            if let Some(cookie) = session.cookie_header.as_deref() {
                req = req.header("Cookie", cookie);
            }

            let resp = req.send().await.map_err(|e| {
                SwileClientError::Upstream(format!("Swile API request failed: {}", e.without_url()))
            })?;

            let status = resp.status();
            let content_type = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_ascii_lowercase();
            let body = resp.text().await.unwrap_or_default();

            if status.as_u16() == 401 {
                return Err(SwileClientError::Unauthorized(
                    "Swile session expired. Please refresh your session token or import a JSON/CSV file."
                        .to_owned(),
                ));
            }
            if status.as_u16() == 403 || content_type.contains("text/html") {
                return Err(SwileClientError::AuthChallenge(
                    "Swile rejected the session (403 / Passkey or anti-bot protection). Refresh your session token or import a JSON/CSV export instead."
                        .to_owned(),
                ));
            }
            if !status.is_success() {
                return Err(SwileClientError::Upstream(format!(
                    "Swile API returned HTTP {}",
                    status.as_u16()
                )));
            }

            pages_fetched += 1;

            let json: Value = serde_json::from_str(&body).map_err(|e| {
                SwileClientError::Upstream(format!("Invalid JSON from Swile API: {e}"))
            })?;
            let raw_items = extract_operations_array(&json)?;
            let page_res = parse_operations_value(&json)?;
            if balance_eur.is_none() {
                balance_eur = page_res.balance_eur;
            }

            refused.extend(page_res.refused);
            add_counts(&mut operation_statuses, page_res.operation_statuses);
            add_counts(&mut transaction_statuses, page_res.transaction_statuses);

            // A page of nothing but card payments or refusals is not the last one; a page of
            // operations already seen is.
            let mut repeats_itself = !page_res.operations.is_empty();
            for op in page_res.operations {
                if seen_external_ids.insert(op.external_id.clone()) {
                    all_ops.push(op);
                    repeats_itself = false;
                }
            }

            if raw_items.is_empty() || repeats_itself || page + 1 >= MAX_PAGES {
                break;
            }

            let Some(candidate) = extract_next_page(&self.api_base, &json, raw_items) else {
                break;
            };
            if !seen_cursors.insert(candidate.cursor_key()) {
                break;
            }
            next_page = Some(candidate);
        }

        // The wallets are what Swile's own app shows. Without them the operations are still kept.
        let wallets = self.fetch_wallets(session).await;
        let (wallets_balance, wallets) = wallets.unzip();
        let balance_eur = wallets_balance.or(balance_eur);

        tracing::info!(
            pages = pages_fetched,
            operations = all_ops.len(),
            "Fetched Swile operations"
        );

        Ok(SwileFetchResult {
            operations: all_ops,
            refused,
            operation_statuses,
            transaction_statuses,
            balance_eur,
            wallets,
        })
    }

    /// The request the web app makes for its list of wallets: their sum, and what each holds.
    async fn fetch_wallets(
        &self,
        session: &SwileStoredSession,
    ) -> Option<(Decimal, Vec<SwileWalletSummary>)> {
        let url = format!("{}/api/wallets/get-wallets", self.wallets_base);
        let mut req = self
            .http
            .get(&url)
            .header("Accept", "application/json")
            .header("X-API-Version", "0")
            .header("X-Lunchr-Platform", "web");
        if let Some(token) = session.access_token.as_deref() {
            req = req.bearer_auth(token);
        }
        if let Some(cookie) = session.cookie_header.as_deref() {
            req = req.header("Cookie", cookie);
        }
        let resp = match req.send().await {
            Ok(resp) => resp,
            Err(e) => {
                tracing::warn!("Swile wallets request failed: {}", e.without_url());
                return None;
            }
        };
        let status = resp.status();
        let body: Option<Value> = resp.json().await.ok();
        let read = body
            .as_ref()
            .filter(|_| status.is_success())
            .and_then(read_wallets);

        // Names and kinds only, never an amount or a label.
        let wallets = body.as_ref().and_then(wallets_array).unwrap_or_default();
        tracing::info!(
            status = status.as_u16(),
            count = wallets.len(),
            kinds = ?wallets.iter().map(|w| short_code(w, "type")).collect::<Vec<_>>(),
            balance_read = read.is_some(),
            json_keys = ?body.as_ref().map(json_keys),
            "Swile wallets response"
        );
        read
    }
}

fn password_grant(email: &str, password: &str) -> serde_json::Map<String, Value> {
    serde_json::Map::from_iter([
        ("grant_type".to_owned(), Value::from("password")),
        ("username".to_owned(), Value::from(email.trim())),
        ("password".to_owned(), Value::from(password)),
    ])
}

/// The key paths of a JSON value, without any value (`error`, `wallets[].balance.value`).
fn json_keys(value: &Value) -> BTreeSet<String> {
    match value {
        Value::Object(obj) => obj
            .iter()
            .flat_map(|(key, child)| {
                let link = if child.is_array() { "" } else { "." };
                let nested = json_keys(child)
                    .into_iter()
                    .map(move |sub| format!("{key}{link}{sub}"));
                std::iter::once(key.clone()).chain(nested)
            })
            .collect(),
        Value::Array(items) => items
            .iter()
            .flat_map(json_keys)
            .map(|sub| format!("[].{sub}"))
            .collect(),
        _ => BTreeSet::new(),
    }
}

/// A value safe to log: a lower-case code such as `invalid_grant`. Anything else, which could quote
/// an address, a password or a one-time code, is left out.
fn short_code<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key)?.as_str().filter(|code| {
        code.len() <= 64 && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
    })
}

fn non_blank(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn classify_token_response(status: u16, body: &Value) -> Result<LoginOutcome, SwileClientError> {
    let success = (200..300).contains(&status);
    if status == 429 {
        return Err(SwileClientError::AuthChallenge(
            "Swile received too many login attempts. Wait a few minutes before you try again."
                .to_owned(),
        ));
    }
    if success
        && let Some(access_token) =
            non_blank(body, "access_token").or_else(|| non_blank(body, "token"))
    {
        return Ok(LoginOutcome::Session(SwileStoredSession {
            access_token: Some(access_token),
            cookie_header: None,
            refresh_token: non_blank(body, "refresh_token"),
        }));
    }

    let error = ["error", "error_code", "code"]
        .iter()
        .filter_map(|key| body.get(*key).and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    let mentions = |words: &[&str]| words.iter().any(|word| error.contains(word));
    if mentions(&["passkey", "webauthn", "captcha"]) || (status == 401 && error.is_empty()) {
        return Err(SwileClientError::AuthChallenge(
            "Swile asks for a Passkey or an anti-bot check, which Picsou cannot answer. Paste a session token or import a JSON/CSV export instead."
                .to_owned(),
        ));
    }

    // The web login reads `missing_authentication_code`; only that answer names the channels a code
    // can go through. `server_error`, with a 500, is what Swile has also answered once it e-mailed
    // the code.
    if mentions(&["missing_authentication_code", "server_error"])
        || (body.get("channel").is_some() && body.get("channels").is_some())
    {
        return Ok(LoginOutcome::OtpRequired);
    }
    if status == 403 || success {
        return Err(SwileClientError::AuthChallenge(
            "Swile returned no access token (Passkey or anti-bot challenge). Paste a session token or import a JSON/CSV export instead."
                .to_owned(),
        ));
    }
    if status >= 500 {
        return Err(SwileClientError::Upstream(format!(
            "Swile auth returned HTTP {status}"
        )));
    }
    // Never Swile's own words: nothing says they do not quote what was sent.
    Err(SwileClientError::Unauthorized(
        "Swile refused the e-mail address or the password.".to_owned(),
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum NextPage {
    Before(String),
    DirectUrl(String),
}

impl NextPage {
    fn cursor_key(&self) -> String {
        match self {
            Self::Before(c) => format!("before:{c}"),
            Self::DirectUrl(u) => format!("url:{u}"),
        }
    }
}

fn value_as_nonempty_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn parse_next_link(api_base: &str, raw_link: &str) -> Option<NextPage> {
    let trimmed = raw_link.trim();
    if trimmed.is_empty() {
        return None;
    }
    let base = url::Url::parse(api_base).ok()?;
    let parsed = if trimmed.starts_with('/') {
        base.join(trimmed).ok()?
    } else {
        url::Url::parse(trimmed).ok()?
    };

    for key in ["before", "cursor"] {
        if let Some((_, val)) = parsed
            .query_pairs()
            .find(|(k, v)| k == key && !v.trim().is_empty())
        {
            return Some(NextPage::Before(val.trim().to_owned()));
        }
    }

    let same_origin = parsed.scheme() == base.scheme()
        && parsed.host_str() == base.host_str()
        && parsed.port_or_known_default() == base.port_or_known_default();
    if same_origin {
        Some(NextPage::DirectUrl(parsed.to_string()))
    } else {
        None
    }
}

fn extract_next_page(api_base: &str, json: &Value, raw_items: &[Value]) -> Option<NextPage> {
    // 1. Explicit cursor / before fields.
    let explicit_cursor = json
        .get("next_cursor")
        .and_then(value_as_nonempty_string)
        .or_else(|| {
            json.get("meta")
                .and_then(|m| m.get("next_cursor"))
                .and_then(value_as_nonempty_string)
        })
        .or_else(|| {
            json.get("pagination")
                .and_then(|p| p.get("next_cursor"))
                .and_then(value_as_nonempty_string)
        })
        .or_else(|| {
            json.get("pagination")
                .and_then(|p| p.get("before"))
                .and_then(value_as_nonempty_string)
        })
        .or_else(|| json.get("before").and_then(value_as_nonempty_string))
        .or_else(|| json.get("cursor").and_then(value_as_nonempty_string));
    if let Some(cursor) = explicit_cursor {
        return Some(NextPage::Before(cursor));
    }

    // 2. links.next / next URL.
    let next_link = json
        .get("links")
        .and_then(|l| l.get("next"))
        .and_then(Value::as_str)
        .or_else(|| json.get("next").and_then(Value::as_str));
    if let Some(link) = next_link
        && let Some(parsed) = parse_next_link(api_base, link)
    {
        return Some(parsed);
    }

    // 3. Safe fallback when has_more is true or a full page (>= PAGE_SIZE) was returned.
    let has_more = json
        .get("has_more")
        .or_else(|| json.get("meta").and_then(|m| m.get("has_more")))
        .or_else(|| json.get("pagination").and_then(|p| p.get("has_more")))
        .and_then(Value::as_bool);
    if has_more == Some(true) || (has_more != Some(false) && raw_items.len() >= PAGE_SIZE) {
        let last = raw_items.last()?.as_object()?;
        for key in ["date", "occurred_at", "executed_at", "created_at", "id"] {
            if let Some(cursor) = last.get(key).and_then(value_as_nonempty_string) {
                return Some(NextPage::Before(cursor));
            }
        }
    }

    None
}

/// Parses either a JSON payload or a CSV export depending on `format` (`"json"`, `"csv"`, `"auto"`).
pub fn parse_import_payload(
    format: &str,
    content: &str,
) -> Result<SwileFetchResult, SwileClientError> {
    let trimmed = content.trim().trim_start_matches('\u{feff}');
    if trimmed.is_empty() {
        return Err(SwileClientError::BadInput(
            "Import content must not be empty".to_owned(),
        ));
    }
    match format.trim().to_ascii_lowercase().as_str() {
        "json" => parse_operations_json(trimmed),
        "csv" => parse_operations_csv(trimmed),
        "auto" | "" => {
            if trimmed.starts_with('{') || trimmed.starts_with('[') {
                parse_operations_json(trimmed)
            } else {
                parse_operations_csv(trimmed)
            }
        }
        other => Err(SwileClientError::BadInput(format!(
            "Unsupported import format: {other}"
        ))),
    }
}

/// Parses a Swile JSON payload (array or `{ operations | items | data: [...] }`).
pub fn parse_operations_json(raw: &str) -> Result<SwileFetchResult, SwileClientError> {
    let value: Value = serde_json::from_str(raw.trim().trim_start_matches('\u{feff}'))
        .map_err(|e| SwileClientError::BadInput(format!("Invalid Swile JSON: {e}")))?;
    parse_operations_value(&value)
}

fn extract_operations_array(value: &Value) -> Result<&[Value], SwileClientError> {
    if let Some(arr) = value.as_array() {
        Ok(arr)
    } else if let Some(arr) = value
        .get("operations")
        .or_else(|| value.get("items"))
        .or_else(|| value.get("transactions"))
        .or_else(|| value.get("data"))
        .and_then(Value::as_array)
    {
        Ok(arr)
    } else {
        Err(SwileClientError::BadInput(
            "JSON payload must be an array or contain an `operations` / `items` / `data` array"
                .to_owned(),
        ))
    }
}

fn parse_operations_value(value: &Value) -> Result<SwileFetchResult, SwileClientError> {
    let items = extract_operations_array(value)?;

    let balance_eur = extract_balance_from_operations_response(value);
    let mut operations = Vec::with_capacity(items.len());
    let mut dup_counter: HashMap<String, usize> = HashMap::new();
    let mut refused = Vec::new();
    let mut operation_statuses = BTreeMap::new();
    let mut transaction_statuses = BTreeMap::new();

    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let operation_word = status_word(obj);
        let transactions: Vec<&serde_json::Map<String, Value>> = obj
            .get("transactions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
            .collect();
        let mut live = Vec::with_capacity(transactions.len());
        let mut some_failed = false;
        for t in &transactions {
            let word = status_word(t);
            some_failed |= FAILED_STATUSES.contains(&word.as_str());
            if !is_dead(&word) {
                live.push(*t);
            }
            *transaction_statuses.entry(word).or_default() += 1;
        }
        let some_dead = live.len() < transactions.len();
        let operation_dead = is_dead(&operation_word);
        let operation_failed = FAILED_STATUSES.contains(&operation_word.as_str());
        *operation_statuses.entry(operation_word).or_default() += 1;
        // shortcut: a refused operation without an id of its own is not removed, since its
        // derived id could be that of a real line; live Swile operations carry an id.
        if operation_dead || (some_dead && live.is_empty()) {
            if operation_failed || some_failed {
                refused.extend(own_external_id(obj));
            }
            continue;
        }

        let date_str = obj
            .get("date")
            .or_else(|| obj.get("executed_at"))
            .or_else(|| obj.get("occurred_at"))
            .or_else(|| obj.get("created_at"))
            .or_else(|| obj.get("transaction_date"))
            .and_then(Value::as_str)
            .ok_or_else(|| {
                SwileClientError::BadInput("Swile operation is missing a date field".to_owned())
            })?;
        let date = parse_flexible_date(date_str).ok_or_else(|| {
            SwileClientError::BadInput(format!("Invalid Swile operation date: {date_str}"))
        })?;

        let raw_amount = match extract_operation_amount_with_split(obj, &live, some_dead) {
            Some(ExtractedOperationAmount::Amount(amt)) => amt,
            Some(ExtractedOperationAmount::SkipPersonalCardOnly) => {
                // The voucher part was refused and the card paid: nothing left the voucher.
                if some_failed {
                    refused.extend(own_external_id(obj));
                }
                continue;
            }
            None => {
                return Err(SwileClientError::BadInput(
                    "Swile operation is missing a valid amount".to_owned(),
                ));
            }
        };
        let op_type = obj
            .get("type")
            .or_else(|| obj.get("kind"))
            .or_else(|| obj.get("operation_type"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_ascii_lowercase();
        // Swile's own operations are signed; a P2P cashback or transfer received has "payment" in
        // its type. The hint is for hand-made imports.
        let amount = if op_type.starts_with("operations::") {
            raw_amount
        } else {
            apply_sign_hint(raw_amount, &op_type)
        };
        let is_topup = amount > Decimal::ZERO
            || op_type.contains("topup")
            || op_type.contains("top_up")
            || op_type.contains("reload")
            || (op_type.contains("credit")
                && !op_type.contains("credit_card")
                && !op_type.contains("creditcard"));

        let merchant_name = obj
            .get("merchant")
            .and_then(|m| {
                m.as_str()
                    .or_else(|| m.get("name").and_then(Value::as_str))
                    .or_else(|| m.get("display_name").and_then(Value::as_str))
            })
            .or_else(|| obj.get("merchant_name").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let description = obj
            .get("name")
            .or_else(|| obj.get("label"))
            .or_else(|| obj.get("description"))
            .or_else(|| obj.get("title"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| merchant_name.clone())
            .unwrap_or_else(|| {
                if is_topup {
                    "Rechargement Swile".to_owned()
                } else {
                    "Paiement Swile".to_owned()
                }
            });

        let currency = obj
            .get("currency")
            .and_then(|c| {
                c.as_str()
                    .or_else(|| c.get("iso_3").and_then(Value::as_str))
            })
            .or_else(|| {
                obj.get("amount")
                    .and_then(|a| a.get("currency"))
                    .and_then(|c| {
                        c.as_str()
                            .or_else(|| c.get("iso_3").and_then(Value::as_str))
                    })
            })
            .map(|c| c.trim().to_ascii_uppercase())
            .filter(|c| c.len() == 3)
            .unwrap_or_else(|| "EUR".to_owned());

        let external_id = own_external_id(obj).unwrap_or_else(|| {
            deterministic_external_id("json", date, amount, &description, &mut dup_counter)
        });

        operations.push(SwileOperation {
            external_id,
            date,
            description,
            merchant_name,
            amount,
            currency,
            is_topup,
        });
    }

    Ok(SwileFetchResult {
        operations,
        refused,
        operation_statuses,
        transaction_statuses,
        balance_eur,
        wallets: None,
    })
}

/// Parses a Swile CSV export (`;` or `,` delimited, FR or EN headers, comma or dot decimals).
pub fn parse_operations_csv(raw: &str) -> Result<SwileFetchResult, SwileClientError> {
    let cleaned = raw.trim().trim_start_matches('\u{feff}');
    let mut lines = cleaned.lines().filter(|l| !l.trim().is_empty());
    let header_line = lines.next().ok_or_else(|| {
        SwileClientError::BadInput("CSV export must contain a header row".to_owned())
    })?;

    let delimiter = if header_line.matches(';').count() >= header_line.matches(',').count()
        && header_line.contains(';')
    {
        ';'
    } else {
        ','
    };

    let headers: Vec<String> = split_csv_line(header_line, delimiter)
        .into_iter()
        .map(|h| normalize_header(&h))
        .collect();

    let date_idx = find_header(
        &headers,
        &[
            "date",
            "dateoperation",
            "datedeoperation",
            "createdat",
            "occurredat",
        ],
    )
    .ok_or_else(|| {
        SwileClientError::BadInput("CSV header must include a date column".to_owned())
    })?;
    let label_idx = find_header(
        &headers,
        &[
            "libelle",
            "label",
            "description",
            "marchand",
            "merchant",
            "commerce",
            "nom",
            "name",
            "titre",
            "title",
        ],
    )
    .ok_or_else(|| {
        SwileClientError::BadInput(
            "CSV header must include a label/merchant/description column".to_owned(),
        )
    })?;
    let amount_idx = find_header(&headers, &["montant", "amount", "valeur", "value"]);
    let debit_idx = find_header(&headers, &["debit", "depense"]);
    let credit_idx = find_header(&headers, &["credit", "rechargement"]);
    if amount_idx.is_none() && debit_idx.is_none() && credit_idx.is_none() {
        return Err(SwileClientError::BadInput(
            "CSV header must include an amount (montant) or debit/credit column".to_owned(),
        ));
    }
    let id_idx = find_header(
        &headers,
        &["id", "externalid", "operationid", "reference", "ref"],
    );
    let currency_idx = find_header(&headers, &["devise", "currency"]);
    let type_idx = find_header(&headers, &["type", "categorie", "kind"]);

    let mut operations = Vec::new();
    let mut dup_counter: HashMap<String, usize> = HashMap::new();

    for (row_num, line) in lines.enumerate() {
        let cols = split_csv_line(line, delimiter);
        let date_raw = cols
            .get(date_idx)
            .map(String::as_str)
            .unwrap_or_default()
            .trim();
        let Some(date) = parse_flexible_date(date_raw) else {
            return Err(SwileClientError::BadInput(format!(
                "Invalid date `{date_raw}` on CSV row {}",
                row_num + 2
            )));
        };

        let label = cols
            .get(label_idx)
            .map(String::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned();
        if label.is_empty() {
            continue;
        }

        let raw_amount = if let Some(idx) = amount_idx {
            let s = cols.get(idx).map(String::as_str).unwrap_or_default();
            parse_decimal_str(s).ok_or_else(|| {
                SwileClientError::BadInput(format!(
                    "Invalid amount `{s}` on CSV row {}",
                    row_num + 2
                ))
            })?
        } else {
            let credit = credit_idx
                .and_then(|i| cols.get(i))
                .and_then(|s| parse_decimal_str(s))
                .unwrap_or(Decimal::ZERO);
            let debit = debit_idx
                .and_then(|i| cols.get(i))
                .and_then(|s| parse_decimal_str(s))
                .unwrap_or(Decimal::ZERO);
            if credit != Decimal::ZERO {
                credit.abs()
            } else {
                -debit.abs()
            }
        };

        let op_type = type_idx
            .and_then(|i| cols.get(i))
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();
        let amount = apply_sign_hint(raw_amount, &op_type);
        let is_topup = amount > Decimal::ZERO;

        let currency = currency_idx
            .and_then(|i| cols.get(i))
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|c| c.len() == 3)
            .unwrap_or_else(|| "EUR".to_owned());

        let external_id = match id_idx
            .and_then(|i| cols.get(i))
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            Some(id) if id.starts_with("swile:") => id.to_owned(),
            Some(id) => format!("swile:{id}"),
            None => deterministic_external_id("csv", date, amount, &label, &mut dup_counter),
        };

        operations.push(SwileOperation {
            external_id,
            date,
            description: label.clone(),
            merchant_name: Some(label),
            amount,
            currency,
            is_topup,
        });
    }

    Ok(SwileFetchResult {
        operations,
        balance_eur: None,
        ..SwileFetchResult::default()
    })
}

fn deterministic_external_id(
    prefix: &str,
    date: NaiveDate,
    amount: Decimal,
    description: &str,
    dup_counter: &mut HashMap<String, usize>,
) -> String {
    let base_key = format!(
        "{}|{}|{}",
        date.format("%Y-%m-%d"),
        amount.normalize(),
        description.trim().to_ascii_lowercase()
    );
    let idx = dup_counter.entry(base_key.clone()).or_insert(0);
    *idx += 1;
    let payload = format!("{base_key}|{}", *idx);
    let hash = Sha256::digest(payload.as_bytes());
    let mut hex = String::with_capacity(16);
    for b in &hash[..8] {
        hex.push_str(&format!("{b:02x}"));
    }
    format!("swile:{prefix}:{hex}")
}

/// The id the operation itself carries, as stored in `transaction.external_id`.
fn own_external_id(obj: &serde_json::Map<String, Value>) -> Option<String> {
    let id = obj
        .get("id")
        .or_else(|| obj.get("operation_id"))
        .or_else(|| obj.get("uuid"))
        .or_else(|| obj.get("external_id"))
        .and_then(value_as_nonempty_string)?;
    Some(if id.starts_with("swile:") {
        id
    } else {
        format!("swile:{id}")
    })
}

/// The status of an operation or of one of its transactions as a word fit for the log: lower-case
/// letters, `absent` without one, `unreadable` for what could be an identifier or a label.
fn status_word(obj: &serde_json::Map<String, Value>) -> String {
    let status = obj
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if status.len() > 40 || status.bytes().any(|b| b.is_ascii_digit()) {
        return "unreadable".to_owned();
    }
    let word: String = status
        .chars()
        .filter(char::is_ascii_alphabetic)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if word.is_empty() {
        "absent".to_owned()
    } else {
        word
    }
}

/// Whether no voucher money moved. A word Picsou does not know keeps the line.
fn is_dead(word: &str) -> bool {
    FAILED_STATUSES.contains(&word) || ASSUMED_DEAD_STATUSES.contains(&word)
}

fn add_counts(total: &mut BTreeMap<String, usize>, page: BTreeMap<String, usize>) {
    for (word, count) in page {
        *total.entry(word).or_default() += count;
    }
}

fn is_personal_card_payment_method(method: &str) -> bool {
    let low = method.trim().to_ascii_lowercase();
    low == "creditcard"
        || low.contains("creditcard")
        || low.contains("credit_card")
        || low.contains("bank_card")
        || low.contains("bankcard")
}

fn is_supported_wallet_kind(kind: &str) -> bool {
    kind.is_empty()
        || kind.contains("meal")
        || kind.contains("restaurant")
        || kind.contains("voucher")
        || kind.contains("gift")
        || kind.contains("cadeau")
        || kind.contains("titre")
}

fn extract_wallet_balance(w: &Value) -> Option<Decimal> {
    let parent_subunit = w.as_object().and_then(parse_subunit);
    for key in [
        "balance",
        "available_balance",
        "current_balance",
        "total_balance",
        "amount",
    ] {
        if let Some(b) = w
            .get(key)
            .and_then(|v| parse_amount_with_parent_subunit(v, parent_subunit))
        {
            return Some(b);
        }
    }
    for key in ["balance_cents", "available_balance_cents", "amount_cents"] {
        if let Some(cents) = w.get(key).and_then(Value::as_i64) {
            return Some(Decimal::new(cents, 2));
        }
    }
    None
}

fn sum_wallets_balance(wallets: &[Value]) -> Option<Decimal> {
    let mut total = Decimal::ZERO;
    let mut found = false;
    for w in wallets {
        let kind = w
            .get("type")
            .or_else(|| w.get("kind"))
            .or_else(|| w.get("wallet_type"))
            .or_else(|| w.get("category"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_ascii_lowercase();
        let effective_kind = if kind == "wallet" {
            w.get("name")
                .or_else(|| w.get("label"))
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase)
                .unwrap_or(kind)
        } else {
            kind
        };
        if !is_supported_wallet_kind(&effective_kind) {
            continue;
        }
        if let Some(b) = extract_wallet_balance(w) {
            total += b;
            found = true;
        }
    }
    found.then_some(total)
}

fn extract_top_level_balance(value: &Value) -> Option<Decimal> {
    let parent_subunit = value.as_object().and_then(parse_subunit);
    for key in [
        "balance",
        "available_balance",
        "wallet_balance",
        "meal_voucher_balance",
    ] {
        if let Some(b) = value
            .get(key)
            .and_then(|v| parse_amount_with_parent_subunit(v, parent_subunit))
        {
            return Some(b);
        }
    }
    None
}

fn extract_balance_from_operations_response(value: &Value) -> Option<Decimal> {
    if let Some(b) = extract_top_level_balance(value) {
        return Some(b);
    }
    if let Some(wallets) = value.get("wallets").and_then(Value::as_array) {
        return sum_wallets_balance(wallets);
    }
    None
}

fn wallets_array(value: &Value) -> Option<&[Value]> {
    value
        .as_array()
        .or_else(|| value.get("wallets").and_then(Value::as_array))
        .map(Vec::as_slice)
}

/// What the meal voucher and gift wallets hold together, and each of them that holds something or is
/// the meal voucher one. Unlike an operation, a wallet states its `balance.value` in euros: `910.32`,
/// and `75` for seventy-five euros. None when there is no such wallet, or when one cannot be read: a
/// partial sum would pass for the balance.
fn read_wallets(value: &Value) -> Option<(Decimal, Vec<SwileWalletSummary>)> {
    fn field<'a>(object: &'a Value, names: &[&str]) -> Option<&'a Value> {
        names
            .iter()
            .find_map(|name| object.get(*name).filter(|v| !v.is_null()))
    }
    fn euros(money: &Value) -> Option<Decimal> {
        match money.get("value")? {
            Value::Number(n) => n.to_string().parse().ok(),
            Value::String(s) => parse_decimal_str(s),
            _ => None,
        }
    }
    let mut total = None;
    let mut wallets = Vec::new();
    for wallet in wallets_array(value)? {
        let kind = field(
            wallet,
            &["type", "walletDisplayType", "wallet_display_type"],
        )?;
        let kind = kind.as_str()?.to_ascii_lowercase();
        if !is_supported_wallet_kind(&kind) {
            continue;
        }
        let total = total.get_or_insert(Decimal::ZERO);
        let closed = ["archivedAt", "archived_at", "expiredAt", "expired_at"];
        if field(wallet, &closed).is_some() {
            continue;
        }
        let balance = wallet.get("balance")?;
        let currency = balance
            .get("currency")
            .and_then(|c| field(c, &["iso3", "iso_3"]));
        if currency.is_some_and(|c| c != "EUR") {
            continue;
        }
        let balance_eur = euros(balance)?;
        *total += balance_eur;
        if balance_eur <= Decimal::ZERO && !kind.contains("meal") {
            continue;
        }
        wallets.push(SwileWalletSummary {
            id: field(wallet, &["id", "uuid"])
                .and_then(value_as_nonempty_string)
                .unwrap_or_default(),
            label: non_blank(wallet, "label"),
            kind,
            gift_type: non_blank(wallet, "giftType").or_else(|| non_blank(wallet, "gift_type")),
            balance_eur,
            currency: "EUR".to_owned(),
            daily_available_eur: field(
                wallet,
                &["dailyAvailableBalance", "daily_available_balance"],
            )
            .and_then(euros),
            expire_on: field(wallet, &["expireOn", "expire_on"])
                .and_then(Value::as_str)
                .and_then(parse_flexible_date),
        });
    }
    Some((total?, wallets))
}

enum ExtractedOperationAmount {
    Amount(Decimal),
    SkipPersonalCardOnly,
}

/// `live` is the transactions of the operation whose status does not rule them out.
fn extract_operation_amount_with_split(
    obj: &serde_json::Map<String, Value>,
    live: &[&serde_json::Map<String, Value>],
    some_dead: bool,
) -> Option<ExtractedOperationAmount> {
    let has_payment_method = live.iter().any(|t| {
        t.get("payment_method")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
    });
    // A dead transaction makes the total of the operation wrong: count what is left.
    if has_payment_method || some_dead {
        let mut wallet_total = Decimal::ZERO;
        let mut wallet_count = 0usize;
        let mut card_count = 0usize;
        for tx in live {
            if let Some(pm) = tx.get("payment_method").and_then(Value::as_str)
                && is_personal_card_payment_method(pm)
            {
                card_count += 1;
                continue;
            }
            if let Some(amt) = extract_operation_amount(tx) {
                wallet_total += amt;
                wallet_count += 1;
            }
        }
        if (wallet_count == 0 && (has_payment_method || card_count > 0))
            || (wallet_total == Decimal::ZERO && card_count > 0)
        {
            return Some(ExtractedOperationAmount::SkipPersonalCardOnly);
        }
        if wallet_count > 0 {
            if wallet_total > Decimal::ZERO
                && extract_operation_amount(obj).is_some_and(|parent| parent < Decimal::ZERO)
            {
                wallet_total = -wallet_total;
            }
            return Some(ExtractedOperationAmount::Amount(wallet_total));
        }
    }
    extract_operation_amount(obj).map(ExtractedOperationAmount::Amount)
}

fn extract_operation_amount(obj: &serde_json::Map<String, Value>) -> Option<Decimal> {
    if let Some(cents) = obj.get("amount_cents").or_else(|| obj.get("cents"))
        && let Some(i) = cents.as_i64()
    {
        return Some(Decimal::new(i, 2));
    }
    let parent_subunit = parse_subunit(obj);
    if let Some(v) = obj.get("amount")
        && let Some(d) = parse_amount_with_parent_subunit(v, parent_subunit)
    {
        return Some(d);
    }
    if let Some(v) = obj.get("value")
        && let Some(d) = parse_amount_with_parent_subunit(v, parent_subunit)
    {
        return Some(d);
    }
    None
}

fn parse_subunit(map: &serde_json::Map<String, Value>) -> Option<i64> {
    let raw = map
        .get("currency")
        .and_then(|c| c.get("subunit_to_unit"))
        .or_else(|| map.get("subunit_to_unit"))?;
    match raw {
        Value::Number(n) => n.as_i64().filter(|&s| s > 0),
        Value::String(s) => s.trim().parse::<i64>().ok().filter(|&v| v > 0),
        _ => None,
    }
}

fn is_json_integer(n: &serde_json::Number) -> bool {
    let s = n.to_string();
    (n.is_i64() || n.is_u64()) && !s.contains('.') && !s.contains('e') && !s.contains('E')
}

fn divide_by_subunit(n: &serde_json::Number, subunit: i64) -> Option<Decimal> {
    let s = n.to_string();
    if !is_json_integer(n) {
        return s.parse::<Decimal>().ok();
    }
    if subunit == 100
        && let Some(i) = n.as_i64()
    {
        return Some(Decimal::new(i, 2));
    }
    let dec = s.parse::<Decimal>().ok()?;
    Some(dec / Decimal::from(subunit))
}

fn parse_amount_with_parent_subunit(v: &Value, parent_subunit: Option<i64>) -> Option<Decimal> {
    if let (Value::Number(n), Some(sub)) = (v, parent_subunit) {
        return divide_by_subunit(n, sub);
    }
    parse_amount_value(v)
}

/// Parses a JSON number, string, or Swile money object `{ value, cents, currency }` into `Decimal`.
///
/// Inside a Swile v3 money object `{ "value": <int>, ... }`, integer JSON values represent minor
/// units (divided by `subunit_to_unit`, defaulting to 100 when omitted). Strings and decimals with
/// a decimal separator (`.`, `,`) remain in major units (EUR).
fn parse_amount_value(v: &Value) -> Option<Decimal> {
    match v {
        Value::Number(n) => n.to_string().parse::<Decimal>().ok(),
        Value::String(s) => parse_decimal_str(s),
        Value::Object(map) => {
            if let Some(cents) = map
                .get("cents")
                .or_else(|| map.get("amount_cents"))
                .and_then(Value::as_i64)
            {
                return Some(Decimal::new(cents, 2));
            }
            if let Some(val) = map.get("value") {
                let subunit = parse_subunit(map);
                return match val {
                    Value::Number(n) => {
                        if let Some(sub) = subunit {
                            return divide_by_subunit(n, sub);
                        }
                        if is_json_integer(n) {
                            return divide_by_subunit(n, 100);
                        }
                        n.to_string().parse::<Decimal>().ok()
                    }
                    Value::String(s) => parse_decimal_str(s),
                    _ => None,
                };
            }
            None
        }
        _ => None,
    }
}

fn apply_sign_hint(amount: Decimal, op_type: &str) -> Decimal {
    if amount == Decimal::ZERO {
        return amount;
    }
    if op_type.contains("refund") {
        amount.abs()
    } else if op_type.contains("debit")
        || op_type.contains("payment")
        || op_type.contains("purchase")
    {
        -amount.abs()
    } else if op_type.contains("credit")
        || op_type.contains("topup")
        || op_type.contains("top_up")
        || op_type.contains("reload")
        || op_type.contains("rechargement")
    {
        amount.abs()
    } else {
        amount
    }
}

fn parse_decimal_str(raw: &str) -> Option<Decimal> {
    let cleaned = raw
        .trim()
        .replace(['\u{00a0}', '\u{202f}', ' ', '€'], "")
        .replace("EUR", "")
        .replace("eur", "");
    if cleaned.is_empty() {
        return None;
    }
    // Handle French decimal comma (`-12,50`) vs dot (`-12.50`).
    let normalized = if cleaned.contains(',') && !cleaned.contains('.') {
        cleaned.replace(',', ".")
    } else if cleaned.contains(',') && cleaned.contains('.') {
        // e.g. `1,234.50` -> strip thousands comma
        cleaned.replace(',', "")
    } else {
        cleaned
    };
    normalized.parse::<Decimal>().ok()
}

fn parse_flexible_date(raw: &str) -> Option<NaiveDate> {
    // None, not a panic, when the tenth byte falls inside a character.
    let day = raw.trim().get(..10)?;
    ["%Y-%m-%d", "%d/%m/%Y", "%d-%m-%Y"]
        .iter()
        .find_map(|format| NaiveDate::parse_from_str(day, format).ok())
}

fn split_csv_line(line: &str, delimiter: char) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(ch);
            }
        } else if ch == '"' {
            in_quotes = true;
        } else if ch == delimiter {
            fields.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    fields.push(cur);
    fields
}

fn normalize_header(raw: &str) -> String {
    raw.trim()
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'à' | 'â' | 'ä' => 'a',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            other => other,
        })
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}

fn find_header(headers: &[String], candidates: &[&str]) -> Option<usize> {
    candidates
        .iter()
        .find_map(|cand| headers.iter().position(|h| h == cand))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_token_response_is_a_session_a_code_request_or_a_refusal() {
        let classify = |status, body: &str| {
            classify_token_response(status, &serde_json::from_str(body).unwrap())
        };
        let code_requests = [
            (
                500,
                r#"{"error":"server_error","error_description":"unexpected condition"}"#,
            ),
            (
                400,
                r#"{"error":"missing_authentication_code","error_description":"d","channel":"email","recipient":"a***@example.com","channels":["email","sms"]}"#,
            ),
            (
                400,
                r#"{"error":"renamed","channel":"email","recipient":"a***@example.com","channels":["email"]}"#,
            ),
        ];
        for (status, body) in code_requests {
            assert!(
                matches!(classify(status, body), Ok(LoginOutcome::OtpRequired)),
                "{body}"
            );
        }
        assert!(matches!(
            classify(400, r#"{"error":"invalid_grant"}"#),
            Err(SwileClientError::Unauthorized(_))
        ));
        assert!(matches!(
            classify(429, r#"{"error":"invalid_grant"}"#),
            Err(SwileClientError::AuthChallenge(_))
        ));
        assert!(matches!(
            classify(401, "{}"),
            Err(SwileClientError::AuthChallenge(_))
        ));
        assert!(matches!(
            classify(
                401,
                r#"{"error":"invalid_token","error_code":"recaptcha_invalid_token"}"#
            ),
            Err(SwileClientError::AuthChallenge(_))
        ));
    }

    #[test]
    fn the_logged_structure_of_a_response_holds_no_value() {
        let body = serde_json::json!({"mfa_token": "secret", "challenge": {"id": "secret"}});
        let keys = json_keys(&body);
        assert_eq!(keys.len(), 3);
        assert!(keys.iter().all(|key| !key.contains("secret")));
        let body = serde_json::json!({"wallets": [{"type": "gift"}, {"type": "x", "label": "y"}]});
        assert_eq!(
            Vec::from_iter(json_keys(&body)),
            ["wallets", "wallets[].label", "wallets[].type"]
        );

        let body = serde_json::json!({
            "error": "missing_authentication_code", "channel": "email",
            "recipient": "a***@example.com", "code": "123456", "phrase": "Bad Secret"
        });
        assert_eq!(
            short_code(&body, "error"),
            Some("missing_authentication_code")
        );
        assert_eq!(short_code(&body, "channel"), Some("email"));
        for key in ["recipient", "code", "phrase", "absent"] {
            assert_eq!(short_code(&body, key), None, "{key}");
        }
    }

    fn d(s: &str) -> Decimal {
        s.parse().unwrap()
    }

    #[test]
    fn parses_swile_v3_json_with_subunits_and_topups() {
        let raw = r#"{
            "balance": { "value": 18450, "currency": { "iso_3": "EUR", "subunit_to_unit": 100 } },
            "operations": [
                {
                    "id": "op-1001",
                    "date": "2026-12-02T12:34:00Z",
                    "name": "Picnic Paris",
                    "merchant": { "name": "Picnic" },
                    "type": "PAYMENT",
                    "status": "COMPLETED",
                    "amount": { "value": 1450, "currency": { "iso_3": "EUR", "subunit_to_unit": 100 } }
                },
                {
                    "id": "op-1002",
                    "date": "2026-12-01T08:00:00Z",
                    "name": "Rechargement Titres-Restaurant",
                    "type": "TOP_UP",
                    "status": "COMPLETED",
                    "amount": { "value": 21000, "currency": { "iso_3": "EUR", "subunit_to_unit": 100 } }
                },
                {
                    "id": "op-declined",
                    "date": "2026-12-03T12:00:00Z",
                    "name": "Declined Burger",
                    "status": "DECLINED",
                    "amount": -12.00
                }
            ]
        }"#;

        let res = parse_operations_json(raw).unwrap();
        assert_eq!(res.balance_eur, Some(d("184.50")));
        assert_eq!(res.operations.len(), 2);

        assert_eq!(res.operations[0].external_id, "swile:op-1001");
        assert_eq!(res.operations[0].amount, d("-14.50"));
        assert!(!res.operations[0].is_topup);
        assert_eq!(res.operations[0].merchant_name.as_deref(), Some("Picnic"));

        assert_eq!(res.operations[1].external_id, "swile:op-1002");
        assert_eq!(res.operations[1].amount, d("210.00"));
        assert!(res.operations[1].is_topup);
    }

    #[test]
    fn parses_french_semicolon_csv_and_generates_deterministic_dedup_ids() {
        let csv = "\u{feff}Date;Libellé;Montant;Devise\n\
                   02/12/2026;Boulangerie Paul;-8,40 €;EUR\n\
                   02/12/2026;Boulangerie Paul;-8,40 €;EUR\n\
                   01/12/2026;Rechargement employeur;198,00;EUR\n";

        let res1 = parse_operations_csv(csv).unwrap();
        let res2 = parse_operations_csv(csv).unwrap();
        assert_eq!(res1.operations.len(), 3);
        assert_eq!(res1.operations[0].amount, d("-8.40"));
        assert_eq!(res1.operations[2].amount, d("198.00"));
        assert!(res1.operations[2].is_topup);

        // Two identical purchases on the same day get distinct IDs, yet re-importing yields exact same IDs!
        assert_ne!(
            res1.operations[0].external_id,
            res1.operations[1].external_id
        );
        assert_eq!(
            res1.operations[0].external_id,
            res2.operations[0].external_id
        );
        assert_eq!(
            res1.operations[1].external_id,
            res2.operations[1].external_id
        );
    }

    #[test]
    fn classifies_bearer_and_cookie_tokens_safely() {
        let bearer =
            SwileClient::session_from_raw_token("Bearer eyJhbGciOiJIUzI1NiJ9.abc.def").unwrap();
        assert_eq!(
            bearer.access_token.as_deref(),
            Some("eyJhbGciOiJIUzI1NiJ9.abc.def")
        );
        assert!(bearer.cookie_header.is_none());

        let cookie =
            SwileClient::session_from_raw_token("Cookie: _swile_session=abc; locale=fr").unwrap();
        assert!(cookie.access_token.is_none());
        assert_eq!(
            cookie.cookie_header.as_deref(),
            Some("_swile_session=abc; locale=fr")
        );
    }

    #[test]
    fn parses_swile_v3_integer_cent_objects_without_subunit_and_preserves_eur_decimals() {
        let raw = r#"{
            "operations": [
                {
                    "id": "gift-credit",
                    "date": "2026-12-10T09:00:00Z",
                    "name": "Gift credit",
                    "amount": { "value": 7500, "currency": { "iso_3": "EUR" } }
                },
                {
                    "id": "omusubi",
                    "date": "2026-12-11T12:30:00Z",
                    "name": "Omusubi Gonbei",
                    "amount": { "value": -1670, "currency": { "iso_3": "EUR", "subunit_to_unit": 100 } }
                },
                {
                    "id": "safaya",
                    "date": "2026-12-12T13:00:00Z",
                    "name": "Boul. Safaya",
                    "amount": { "value": -890 }
                },
                {
                    "id": "meal-credit",
                    "date": "2026-12-01T08:00:00Z",
                    "name": "Meal vouchers credit",
                    "amount": { "value": 16116, "subunit_to_unit": 100 }
                },
                {
                    "id": "decimal-in-object",
                    "date": "2026-12-05T12:00:00Z",
                    "name": "Cafe Decimal",
                    "amount": { "value": -14.5, "currency": { "iso_3": "EUR" } }
                },
                {
                    "id": "string-in-object",
                    "date": "2026-12-06T12:00:00Z",
                    "name": "Cafe String",
                    "amount": { "value": "-14.50", "currency": { "iso_3": "EUR" } }
                },
                {
                    "id": "flat-float",
                    "date": "2026-12-07T12:00:00Z",
                    "name": "Flat Float",
                    "amount": -9.95
                },
                {
                    "id": "flat-string",
                    "date": "2026-12-08T12:00:00Z",
                    "name": "Flat String",
                    "amount": "-12,30 €"
                }
            ]
        }"#;

        let res = parse_operations_json(raw).unwrap();
        assert_eq!(res.operations.len(), 8);
        assert_eq!(res.operations[0].amount, d("75.00"));
        assert!(res.operations[0].is_topup);
        assert_eq!(res.operations[1].amount, d("-16.70"));
        assert_eq!(res.operations[2].amount, d("-8.90"));
        assert_eq!(res.operations[3].amount, d("161.16"));
        assert!(res.operations[3].is_topup);
        assert_eq!(res.operations[4].amount, d("-14.5"));
        assert_eq!(res.operations[5].amount, d("-14.50"));
        assert_eq!(res.operations[6].amount, d("-9.95"));
        assert_eq!(res.operations[7].amount, d("-12.30"));
    }

    #[test]
    fn splits_mixed_wallet_and_credit_card_transactions_and_skips_card_only() {
        let raw = r#"{
            "operations": [
                {
                    "id": "split-meal-and-card",
                    "date": "2026-12-10T12:15:00Z",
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
                    "id": "split-meal-and-gift",
                    "date": "2026-12-11T12:15:00Z",
                    "name": "Fnac + Dej",
                    "type": "PAYMENT",
                    "amount": { "value": -3200, "currency": { "iso_3": "EUR" } },
                    "transactions": [
                        {
                            "payment_method": "Wallets::MealVoucherWallet",
                            "amount": { "value": -1500 }
                        },
                        {
                            "payment_method": "Wallets::GiftWallet",
                            "amount": { "value": -1000 }
                        },
                        {
                            "payment_method": "bank_card",
                            "amount": { "value": -700 }
                        }
                    ]
                },
                {
                    "id": "card-only",
                    "date": "2026-12-12T20:00:00Z",
                    "name": "Weekend Dinner",
                    "type": "PAYMENT",
                    "amount": { "value": -4200, "currency": { "iso_3": "EUR" } },
                    "transactions": [
                        {
                            "payment_method": "CreditCard",
                            "amount": { "value": -4200, "currency": { "iso_3": "EUR" } }
                        }
                    ]
                }
            ]
        }"#;

        let res = parse_operations_json(raw).unwrap();
        assert_eq!(res.operations.len(), 2);
        assert_eq!(res.operations[0].external_id, "swile:split-meal-and-card");
        assert_eq!(res.operations[0].amount, d("-25.00"));
        assert_eq!(res.operations[1].external_id, "swile:split-meal-and-gift");
        assert_eq!(res.operations[1].amount, d("-25.00"));
    }

    #[test]
    fn the_wallets_add_up_in_euros_without_the_closed_or_foreign_ones() {
        let eur = |kind: &str, value: Value| {
            serde_json::json!({
                "type": kind,
                "balance": { "value": value, "currency": { "iso3": "EUR" } },
                "archivedAt": null,
                "expiredAt": null
            })
        };
        let meal = eur("meal_voucher", serde_json::json!(910.32));
        // A whole number is still in euros.
        let gift = eur("gift", serde_json::json!(75));
        let mut expired = eur("gift", serde_json::json!(40));
        expired["expiredAt"] = "2025-01-31T00:00:00Z".into();
        let mut archived = eur("gift", serde_json::json!(30));
        archived["archivedAt"] = "2025-01-31T00:00:00Z".into();
        let mut foreign = eur("gift", serde_json::json!(20));
        foreign["balance"]["currency"]["iso3"] = "BRL".into();
        let personal = eur("currency", serde_json::json!(999));
        let sum = |wallets: &[&Value]| {
            read_wallets(&serde_json::json!({"wallets": wallets})).map(|r| r.0)
        };
        assert_eq!(
            sum(&[&meal, &gift, &expired, &archived, &foreign, &personal]),
            Some(d("985.32"))
        );
        assert_eq!(sum(&[&expired]), Some(Decimal::ZERO));
        assert_eq!(sum(&[&personal]), None);
        assert_eq!(sum(&[]), None);
        let unreadable = eur("gift", Value::Null);
        assert_eq!(sum(&[&meal, &unreadable]), None);
        assert_eq!(read_wallets(&serde_json::json!({"error": "x"})), None);

        // A root array of operations is not a list of wallets.
        let ops = parse_operations_json(
            r#"[{ "id": "op-1", "date": "2026-12-01", "name": "Lunch", "amount": -12.50 }]"#,
        )
        .unwrap();
        assert_eq!(ops.balance_eur, None);
    }

    #[test]
    fn each_open_wallet_keeps_what_the_member_sees_and_nothing_personal() {
        let money =
            |value: Value| serde_json::json!({ "value": value, "currency": { "iso3": "EUR" } });
        let body = serde_json::json!([
            {
                "id": "w-meal", "label": "Titres-resto", "type": "meal_voucher", "giftType": null,
                "balance": money(serde_json::json!(0)),
                "dailyAvailableBalance": money(serde_json::json!(25)),
                "owner": { "email": "doe@example.com" }
            },
            {
                "id": 42, "label": " ", "type": "gift", "giftType": "christmas",
                "balance": money(serde_json::json!(75.1)), "expireOn": "2026-12-31T23:59:59Z"
            },
            { "id": "w-spent", "type": "gift", "balance": money(serde_json::json!(0)) }
        ]);
        let (total, wallets) = read_wallets(&body).unwrap();
        assert_eq!(total, d("75.1"));
        // An empty gift wallet is gone; the meal voucher one stays, even empty.
        let stored = stored_wallets(&wallets).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&stored).unwrap(),
            serde_json::json!([
                {
                    "id": "w-meal", "label": "Titres-resto", "kind": "meal_voucher",
                    "balanceEur": "0", "currency": "EUR", "dailyAvailableEur": "25"
                },
                {
                    "id": "42", "kind": "gift", "giftType": "christmas",
                    "balanceEur": "75.1", "currency": "EUR", "expireOn": "2026-12-31"
                }
            ])
        );
        assert_eq!(
            serde_json::from_str::<Vec<SwileWalletSummary>>(&stored).unwrap(),
            wallets
        );
    }

    #[test]
    fn extracts_next_page_cursors_links_and_safe_fallbacks() {
        let api_base = "https://neobank-api.swile.co";
        let raw_items = vec![serde_json::json!({
            "id": "op-last",
            "date": "2026-12-01T12:00:00Z"
        })];

        let with_pagination_before = serde_json::json!({
            "pagination": { "before": "cursor-abc" }
        });
        assert_eq!(
            extract_next_page(api_base, &with_pagination_before, &raw_items),
            Some(NextPage::Before("cursor-abc".to_owned()))
        );

        let with_links_next = serde_json::json!({
            "links": { "next": "https://neobank-api.swile.co/api/v3/user/operations?per=50&before=2026-12-01T12%3A00%3A00Z" }
        });
        assert_eq!(
            extract_next_page(api_base, &with_links_next, &raw_items),
            Some(NextPage::Before("2026-12-01T12:00:00Z".to_owned()))
        );

        // External host in links.next must be rejected to never leak credentials.
        let with_foreign_next = serde_json::json!({
            "links": { "next": "https://evil.example.com/steal" }
        });
        assert_eq!(
            extract_next_page(api_base, &with_foreign_next, &raw_items),
            None
        );

        // has_more fallback uses last raw item timestamp.
        let with_has_more = serde_json::json!({ "meta": { "has_more": true } });
        assert_eq!(
            extract_next_page(api_base, &with_has_more, &raw_items),
            Some(NextPage::Before("2026-12-01T12:00:00Z".to_owned()))
        );
    }

    fn parse(operations: Value) -> SwileFetchResult {
        parse_operations_value(&operations).unwrap()
    }

    fn kept(result: &SwileFetchResult) -> Vec<(&str, String)> {
        result
            .operations
            .iter()
            .map(|o| (o.external_id.as_str(), o.amount.to_string()))
            .collect()
    }

    fn operation(id: &str, transactions: &Value) -> Value {
        json!({ "id": id, "date": "2025-03-10", "amount": { "value": -4200 },
                "transactions": transactions })
    }

    #[test]
    fn a_dead_status_leaves_the_operation_out_and_only_a_failed_one_removes_it() {
        let failed: &[&str] = &["DECLINED", "Cancelled", "canceled"];
        let assumed = [
            " refused ",
            "Rejected",
            "FAILED",
            "expired",
            "ABANDONED",
            "aborted",
        ];
        for status in failed.iter().copied().chain(assumed) {
            for row in [
                json!({ "id": "a", "status": status }),
                operation(
                    "a",
                    &json!([{ "status": status, "amount": { "value": -4200 } }]),
                ),
                operation(
                    "a",
                    &json!([{ "status": status, "payment_method": "Wallets::MealVoucherWallet" }]),
                ),
            ] {
                let result = parse(json!([row]));
                assert!(result.operations.is_empty(), "{status}");
                let removed: &[&str] = if failed.contains(&status) {
                    &["swile:a"]
                } else {
                    &[]
                };
                assert_eq!(result.refused, removed, "{status}");
            }
        }
    }

    #[test]
    fn a_released_or_unknown_status_keeps_the_purchase_and_every_word_is_counted() {
        let result = parse(json!([
            operation("a", &json!([{ "status": "RELEASED" }])),
            operation("b", &json!([{ "status": "ON_HOLD" }])),
            operation("c", &json!([{ "status": "ref 4521 Bistro" }])),
            operation("d", &json!([{ "status": "CAPTURED" }, {}])),
        ]));
        assert_eq!(result.operations.len(), 4);
        assert!(result.refused.is_empty());
        let count = |m: &BTreeMap<String, usize>| {
            m.iter()
                .map(|(w, n)| format!("{w}={n}"))
                .collect::<Vec<_>>()
        };
        assert_eq!(count(&result.operation_statuses), ["absent=4"]);
        assert_eq!(
            count(&result.transaction_statuses),
            [
                "absent=1",
                "captured=1",
                "onhold=1",
                "released=1",
                "unreadable=1"
            ]
        );
    }

    #[test]
    fn a_mixed_operation_keeps_its_accepted_part() {
        let part = |status: &str, method: Option<&str>, cents: i64| json!({ "status": status, "payment_method": method, "amount": { "value": cents } });
        let voucher = Some("Wallets::MealVoucherWallet");
        let card = Some("CreditCard");
        let result = parse(json!([
            operation(
                "a",
                &json!([
                    part("DECLINED", voucher, -4200),
                    part("CAPTURED", voucher, -900)
                ])
            ),
            operation(
                "b",
                &json!([part("DECLINED", None, -4200), part("CAPTURED", None, -900)])
            ),
            // The voucher was refused and the card paid it all.
            operation(
                "c",
                &json!([
                    part("DECLINED", voucher, -4200),
                    part("CAPTURED", card, -4200)
                ])
            ),
            // A card payment with no refusal is left out, and nothing is removed for it.
            operation("d", &json!([part("CAPTURED", card, -4200)])),
        ]));
        assert_eq!(
            kept(&result),
            [
                ("swile:a", "-9.00".to_owned()),
                ("swile:b", "-9.00".to_owned())
            ]
        );
        assert_eq!(result.refused, ["swile:c"]);
    }

    /// Every shape of operation seen on the real API, with made-up values.
    #[test]
    fn the_shapes_of_the_real_api_are_read_as_swile_shows_them() {
        let money = |cents: i64| json!({ "value": cents, "currency": { "iso_3": "EUR" } });
        let tx = |status: &str, method: Option<&str>, cents: i64| json!({ "status": status, "payment_method": method, "amount": money(cents) });
        let op = |id: &str, kind: &str, cents: i64, transactions: Vec<Value>| {
            json!({ "id": id, "type": format!("Operations::{kind}"), "name": id,
                    "date": "2025-03-10T12:30:00.000+01:00", "amount": money(cents),
                    "transactions": transactions })
        };
        let meal = Some("Wallets::MealVoucherWallet");
        let gift = Some("Wallets::GiftWallet");
        let result = parse(json!({ "has_more": false, "next_cursor": null, "items": [
            op("meal", "Merchant", -900, vec![tx("CAPTURED", meal, -900)]),
            op("mixed", "Merchant", -4200, vec![
                tx("CAPTURED", Some("CreditCard"), -1700), tx("CAPTURED", meal, -2500)]),
            op("gift", "Merchant", -3000, vec![tx("CAPTURED", gift, -3000)]),
            op("declined", "Merchant", -4200, vec![tx("DECLINED", None, -4200)]),
            op("topup", "Emission", 20000, vec![tx("VALIDATED", meal, 20000)]),
            op("lapsed", "Benefits::Expiration", -150, vec![tx("VALIDATED", gift, -150)]),
            op("taken-back", "Payments::ForcedCompensation", -800, vec![
                tx("CAPTURED", meal, -800)]),
            op("cashback", "P2PPayments::Cashback", 120, vec![tx("VALIDATED", meal, 120)]),
        ] }));
        let expected = [
            ("swile:meal", "-9.00"),
            ("swile:mixed", "-25.00"),
            ("swile:gift", "-30.00"),
            ("swile:topup", "200.00"),
            ("swile:lapsed", "-1.50"),
            ("swile:taken-back", "-8.00"),
            ("swile:cashback", "1.20"),
        ];
        assert_eq!(
            kept(&result),
            expected.map(|(id, amount)| (id, amount.to_owned()))
        );
        assert_eq!(result.refused, ["swile:declined"]);
    }
}
