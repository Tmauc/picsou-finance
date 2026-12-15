//! Pure-HTTP Tricount (bunq) API client.
//!
//! Protocol:
//! 1. `POST /v1/session-registry-installation` with a fresh RSA-2048 SPKI public key and random
//!    UUIDv4 `app-id` -> yields `Token.token` and `UserPerson.id`.
//! 2. `GET /v1/user/{user_id}/registry?public_identifier_token={public_key}` authenticated with
//!    `X-Bunq-Client-Authentication: <token>` -> yields the registry title, currency, members,
//!    and entries with per-member allocations.
//!
//! To correct an amount ([`RegistryEditor`]), in the same session:
//! 3. `POST /v1/user/{user_id}/registry-synchronization` attaches the registry to the session,
//!    which is what lets it write.
//! 4. `PUT /v1/user/{user_id}/registry/{registry_id}/registry-entry/{entry_id}` with the whole
//!    entry: what is left out is lost.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::NaiveDate;
use regex::Regex;
use reqwest::{Client, Method, RequestBuilder};
use rsa::pkcs8::EncodePublicKey;
use rsa::{PrivateKey, PublicKey};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::ledger::decimal::{HALF_UP, set_scale};

fn bad_gateway(detail: impl Into<String>) -> AppError {
    AppError::status(http::StatusCode::BAD_GATEWAY, detail)
}

const USER_AGENT: &str = "com.bunq.tricount.android:RELEASE:14.10.1:500004160:ANDROID:13:C";
const RSA_BITS: usize = 2048;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// Between two corrections, or bunq answers 429.
const WRITE_PAUSE: Duration = Duration::from_millis(150);

static PUBLIC_KEY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^[A-Za-z0-9_-]{8,64}$").expect("valid public key regex"));

/// Extracts and strictly validates a Tricount public identifier key from either a raw key or a
/// `https://tricount.com/<key>` URL. Rejects any other host or invalid characters to prevent SSRF.
pub fn extract_public_key(raw: &str) -> AppResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::BadRequest(
            "Tricount link or key must not be empty".to_owned(),
        ));
    }

    let candidate = if trimmed.contains("://")
        || trimmed.starts_with("tricount.com/")
        || trimmed.starts_with("www.tricount.com/")
    {
        let with_scheme = if trimmed.contains("://") {
            trimmed.to_owned()
        } else {
            format!("https://{trimmed}")
        };
        let parsed = Url::parse(&with_scheme)
            .map_err(|_| AppError::BadRequest("Invalid Tricount URL".to_owned()))?;
        match parsed.scheme() {
            "http" | "https" => {}
            _ => {
                return Err(AppError::BadRequest(
                    "Tricount URL must use http or https".to_owned(),
                ));
            }
        }
        let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
        if host != "tricount.com" && host != "www.tricount.com" {
            return Err(AppError::BadRequest(
                "URL must point to tricount.com".to_owned(),
            ));
        }
        let segments: Vec<&str> = parsed
            .path_segments()
            .map(|s| s.filter(|seg| !seg.is_empty()).collect())
            .unwrap_or_default();
        if segments.len() != 1 {
            return Err(AppError::BadRequest(
                "Tricount URL must be of the form https://tricount.com/<key>".to_owned(),
            ));
        }
        segments[0].to_owned()
    } else {
        trimmed.to_owned()
    };

    if !PUBLIC_KEY_RE.is_match(&candidate) {
        return Err(AppError::BadRequest(
            "Invalid Tricount public key (expected 8 to 64 alphanumeric, '-' or '_' characters)"
                .to_owned(),
        ));
    }
    Ok(candidate)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAllocation {
    pub member_name: String,
    pub share_amount: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedEntry {
    pub external_uuid: String,
    pub entry_date: NaiveDate,
    pub entry_type: String,
    pub description: String,
    pub payer_name: String,
    pub total_amount: Decimal,
    pub currency: String,
    pub allocations: Vec<ParsedAllocation>,
}

impl ParsedEntry {
    /// Computes `(self_share, other_share)` for the given `self_alias` (case-insensitive trimmed).
    pub fn shares_for(&self, self_alias: &str) -> (Decimal, Decimal) {
        let wanted = normalize_alias(self_alias);
        let mut self_share = Decimal::ZERO;
        let mut other_share = Decimal::ZERO;
        for alloc in &self.allocations {
            if normalize_alias(&alloc.member_name) == wanted {
                self_share += alloc.share_amount;
            } else {
                other_share += alloc.share_amount;
            }
        }
        if self.allocations.is_empty() {
            return (Decimal::ZERO, Decimal::ZERO);
        }
        (self_share, other_share)
    }

    pub fn is_paid_by(&self, self_alias: &str) -> bool {
        normalize_alias(&self.payer_name) == normalize_alias(self_alias)
    }
}

pub fn normalize_alias(alias: &str) -> String {
    alias.trim().to_lowercase()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedRegistry {
    pub public_key: String,
    pub title: String,
    pub currency: String,
    pub members: Vec<String>,
    pub entries: Vec<ParsedEntry>,
}

fn generate_rsa_public_pem() -> AppResult<String> {
    let key = PrivateKey::new(&mut rand::rngs::SysRng, RSA_BITS).map_err(AppError::internal)?;
    let der = PublicKey::from(&key)
        .to_public_key_der()
        .map_err(AppError::internal)?;
    let encoded = STANDARD.encode(der.as_bytes());
    let mut pem = String::from("-----BEGIN PUBLIC KEY-----\n");
    for chunk in encoded.as_bytes().chunks(64) {
        pem.push_str(std::str::from_utf8(chunk).expect("base64 is ascii"));
        pem.push('\n');
    }
    pem.push_str("-----END PUBLIC KEY-----\n");
    Ok(pem)
}

/// An anonymous installation of the app, as bunq wants one before any call.
struct Session {
    http: Client,
    base: String,
    app_id: String,
    token: String,
    user_id: i64,
}

impl Session {
    async fn open(base_url: &str) -> AppResult<Self> {
        let base = base_url.trim_end_matches('/').to_owned();
        let pub_pem = tokio::task::spawn_blocking(generate_rsa_public_pem)
            .await
            .map_err(AppError::internal)??;
        let app_id = Uuid::new_v4().to_string();
        let http = Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(AppError::internal)?;

        let install_resp = http
            .post(format!("{base}/v1/session-registry-installation"))
            .header("User-Agent", USER_AGENT)
            .header("app-id", &app_id)
            .header("X-Bunq-Client-Request-Id", Uuid::new_v4().to_string())
            .json(&json!({
                "app_installation_uuid": app_id,
                "client_public_key": pub_pem,
                "device_description": "Android",
            }))
            .send()
            .await
            .map_err(|e| {
                tracing::warn!("Tricount installation request failed: {}", e.without_url());
                bad_gateway("Failed to reach Tricount API")
            })?;

        if !install_resp.status().is_success() {
            let status = install_resp.status();
            tracing::warn!("Tricount installation returned HTTP {status}");
            return Err(bad_gateway(format!(
                "Tricount session initialization failed (HTTP {status})"
            )));
        }

        let install_json: Value = install_resp.json().await.map_err(|e| {
            tracing::warn!(
                "Invalid JSON from Tricount installation: {}",
                e.without_url()
            );
            bad_gateway("Invalid response from Tricount API")
        })?;

        let (token, user_id) = parse_installation_response(&install_json)?;
        Ok(Self {
            http,
            base,
            app_id,
            token,
            user_id,
        })
    }

    /// A request under the session's user, `path` starting after its id.
    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let url = format!("{}/v1/user/{}/{path}", self.base, self.user_id);
        self.http
            .request(method, url)
            .header("User-Agent", USER_AGENT)
            .header("app-id", &self.app_id)
            .header("X-Bunq-Client-Request-Id", Uuid::new_v4().to_string())
            .header("X-Bunq-Client-Authentication", &self.token)
    }

    async fn registry(&self, public_key: &str) -> AppResult<Value> {
        let reg_resp = self
            .request(Method::GET, "registry")
            .query(&[("public_identifier_token", public_key)])
            .send()
            .await
            .map_err(|e| {
                // The URL carries the sharing key, which opens the Tricount to anyone.
                tracing::warn!("Tricount registry request failed: {}", e.without_url());
                bad_gateway("Failed to fetch Tricount registry")
            })?;

        if reg_resp.status() == reqwest::StatusCode::NOT_FOUND
            || reg_resp.status() == reqwest::StatusCode::FORBIDDEN
        {
            return Err(AppError::NotFound(
                "Tricount not found or not accessible with this link".to_owned(),
            ));
        }
        if !reg_resp.status().is_success() {
            let status = reg_resp.status();
            tracing::warn!("Tricount registry returned HTTP {status}");
            return Err(bad_gateway(format!(
                "Tricount registry fetch failed (HTTP {status})"
            )));
        }

        reg_resp.json().await.map_err(|e| {
            tracing::warn!("Invalid JSON from Tricount registry: {}", e.without_url());
            bad_gateway("Invalid Tricount registry response")
        })
    }

    /// Sends something that changes the Tricount.
    async fn write(&self, method: Method, path: &str, body: &Value) -> AppResult<()> {
        let answer = self
            .request(method, path)
            .json(body)
            .send()
            .await
            .map_err(|e| {
                tracing::warn!("Tricount write request failed: {}", e.without_url());
                bad_gateway("Tricount did not answer. Sync it to see whether the change was made.")
            })?;
        let status = answer.status();
        if status == reqwest::StatusCode::OK {
            return Ok(());
        }
        tracing::warn!("Tricount write returned HTTP {status}");
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(AppError::status(
                http::StatusCode::TOO_MANY_REQUESTS,
                "Tricount asks to slow down. Try again in a few minutes.",
            ));
        }
        Err(bad_gateway(format!(
            "Tricount refused the change (HTTP {status})"
        )))
    }
}

/// Fetches and parses a Tricount registry from `base_url` (production `https://api.tricount.bunq.com`
/// or a mock server URL in tests).
pub async fn fetch_registry(base_url: &str, public_key: &str) -> AppResult<ParsedRegistry> {
    let public_key = extract_public_key(public_key)?;
    let session = Session::open(base_url).await?;
    parse_registry_response(&public_key, &session.registry(&public_key).await?)
}

/// Corrects the amounts of a Tricount, all within one session.
pub struct RegistryEditor {
    session: Session,
    registry_id: i64,
    currency: String,
    /// The entries as Tricount sent them when the session opened, by uuid.
    entries: HashMap<String, Value>,
    pause: Duration,
    wrote: bool,
}

impl RegistryEditor {
    pub async fn open(base_url: &str, public_key: &str) -> AppResult<Self> {
        let public_key = extract_public_key(public_key)?;
        let session = Session::open(base_url).await?;
        let answer = session.registry(&public_key).await?;
        let registry = registry_of(&answer)?;
        let registry_id = registry
            .get("id")
            .and_then(Value::as_i64)
            .ok_or_else(unreadable)?;
        let entries = registry
            .get("all_registry_entry")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|raw| raw.get("RegistryEntry").unwrap_or(raw))
            .filter_map(|entry| Some((entry_uuid(entry)?, entry.clone())))
            .collect();
        let currency = registry_currency(registry);
        session
            .write(
                Method::POST,
                "registry-synchronization",
                &json!({
                    "all_registry_active": [{ "public_identifier_token": public_key }],
                    "all_registry_archived": [],
                    "all_registry_deleted": [],
                }),
            )
            .await?;
        Ok(Self {
            session,
            registry_id,
            currency,
            entries,
            // A plain http server is a local mock: bunq is only reached over https.
            pause: if base_url.starts_with("http://") {
                Duration::ZERO
            } else {
                WRITE_PAUSE
            },
            wrote: false,
        })
    }

    /// Makes `total` the amount of an expense, each member keeping their proportion of it.
    /// `known` is the amount the caller believes it has: an expense edited since is left alone.
    pub async fn set_total(
        &mut self,
        external_uuid: &str,
        known: Decimal,
        total: Decimal,
    ) -> AppResult<ParsedEntry> {
        let entry = self.entries.get(external_uuid).ok_or_else(|| {
            AppError::NotFound(
                "This expense is no longer in the Tricount. Sync it first.".to_owned(),
            )
        })?;
        let id = entry
            .get("id")
            .and_then(Value::as_i64)
            .ok_or_else(unreadable)?;
        let corrected = corrected_entry(entry, &self.currency, known, total)?;
        let body = entry_body(&corrected).ok_or_else(unreadable)?;
        let parsed = parse_entry(&corrected, &self.currency).ok_or_else(unreadable)?;

        if self.wrote {
            tokio::time::sleep(self.pause).await;
        }
        self.wrote = true;
        let path = format!("registry/{}/registry-entry/{id}", self.registry_id);
        self.session.write(Method::PUT, &path, &body).await?;
        Ok(parsed)
    }
}

fn unreadable() -> AppError {
    bad_gateway("Tricount sent this expense in a form Picsou cannot rewrite safely")
}

/// The entry with its new amount and allocations, every other field untouched. The cent the
/// rounding leaves goes to the last member who takes part.
fn corrected_entry(
    entry: &Value,
    registry_currency: &str,
    known: Decimal,
    total: Decimal,
) -> AppResult<Value> {
    let is = |key: &str, wanted: &str| entry.get(key).and_then(Value::as_str) == Some(wanted);
    if !is("type_transaction", "NORMAL") || !is("status", "ACTIVE") {
        return Err(AppError::BadRequest(
            "Only an active expense can be corrected, not an income or a reimbursement".to_owned(),
        ));
    }
    let in_registry_currency = |amount: &Value| {
        amount
            .get("currency")
            .and_then(Value::as_str)
            .is_some_and(|c| c.eq_ignore_ascii_case(registry_currency))
    };
    let set = |key: &str| entry.get(key).filter(|v| !v.is_null());
    if !set("amount").is_some_and(in_registry_currency)
        || set("amount_local").is_some_and(|a| !in_registry_currency(a))
        || set("exchange_rate").is_some_and(|rate| parse_decimal(rate) != Some(Decimal::ONE))
    {
        return Err(AppError::BadRequest(
            "An expense in another currency than its Tricount is corrected in Tricount only"
                .to_owned(),
        ));
    }

    // An expense is below zero, and so is each part of it.
    let spent = |holder: &Value| {
        let value = parse_decimal(holder.get("amount")?.get("value")?)?;
        (value <= Decimal::ZERO).then_some(-value)
    };
    if spent(entry).ok_or_else(unreadable)? != known {
        return Err(AppError::BadRequest(
            "This expense has changed in Tricount. Sync it first.".to_owned(),
        ));
    }
    let parts: Vec<Decimal> = entry
        .get("allocations")
        .and_then(Value::as_array)
        .and_then(|all| all.iter().map(spent).collect())
        .ok_or_else(unreadable)?;
    let sum: Decimal = parts.iter().copied().sum();
    let last = parts
        .iter()
        .rposition(|part| !part.is_zero())
        .ok_or_else(unreadable)?;
    let mut scaled: Vec<Decimal> = parts
        .iter()
        .map(|part| set_scale(*part * total / sum, 2, HALF_UP))
        .collect();
    let rest = total - scaled.iter().copied().sum::<Decimal>();
    scaled[last] += rest;
    if scaled[last] < Decimal::ZERO {
        return Err(AppError::BadRequest(
            "The bank amount is too small to be shared between the members".to_owned(),
        ));
    }

    let mut corrected = entry.clone();
    corrected["amount"]["value"] = json!(format!("-{total:.2}"));
    for (i, part) in scaled
        .iter()
        .enumerate()
        .filter(|(i, _)| !parts[*i].is_zero())
    {
        corrected["allocations"][i]["amount"]["value"] = json!(format!("-{part:.2}"));
    }
    Ok(corrected)
}

/// The body that writes an entry back. bunq refuses the entry's own `type`, and what it does not
/// find here it erases: `None` if something it needs is missing from what it sent.
fn entry_body(entry: &Value) -> Option<Value> {
    let text = |key: &str| entry.get(key).and_then(Value::as_str);
    let money = |holder: &Value| {
        let amount = holder.get("amount")?;
        Some(json!({ "currency": amount.get("currency")?, "value": amount.get("value")? }))
    };
    let allocations: Option<Vec<Value>> = entry
        .get("allocations")?
        .as_array()?
        .iter()
        .map(|allocation| {
            let kind = allocation.get("type")?.as_str()?;
            let mut part = json!({
                "membership_uuid": membership_uuid(allocation.get("membership")?)?,
                "amount": money(allocation)?,
                "type": kind,
            });
            if kind == "RATIO"
                && let Some(ratio) = allocation.get("share_ratio").filter(|r| !r.is_null())
            {
                part["share_ratio"] = ratio.clone();
            }
            Some(part)
        })
        .collect();
    let mut body = json!({
        "description": text("description")?,
        "amount": money(entry)?,
        "membership_uuid_owner": membership_uuid(entry.get("membership_owned")?)?,
        "allocations": allocations?,
        "type_transaction": text("type_transaction")?,
        "status": text("status")?,
        "date": text("date")?,
    });
    for key in ["category", "category_custom"] {
        if let Some(value) = text(key).filter(|v| !v.is_empty()) {
            body[key] = json!(value);
        }
    }
    let attachments: Option<Vec<Value>> = match entry.get("attachment") {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(attachments) => attachments
            .as_array()?
            .iter()
            .map(|a| Some(json!({ "id": a.get("id")?.as_i64()? })))
            .collect(),
    };
    let attachments = attachments?;
    if !attachments.is_empty() {
        body["attachment"] = json!(attachments);
    }
    Some(body)
}

/// A membership comes wrapped in an object named after its kind.
fn membership_uuid(membership: &Value) -> Option<&str> {
    membership
        .as_object()?
        .values()
        .find_map(|inner| inner.get("uuid")?.as_str())
}

fn parse_installation_response(value: &Value) -> AppResult<(String, i64)> {
    let items = value
        .get("Response")
        .and_then(Value::as_array)
        .ok_or_else(|| bad_gateway("Missing Response array in Tricount installation"))?;

    let mut token: Option<String> = None;
    let mut user_id: Option<i64> = None;
    for item in items {
        if let Some(t) = item
            .get("Token")
            .and_then(|v| v.get("token"))
            .and_then(Value::as_str)
        {
            token = Some(t.to_owned());
        }
        for key in ["UserPerson", "UserLight", "UserApiKey", "UserCompany"] {
            if let Some(id) = item
                .get(key)
                .and_then(|v| v.get("id"))
                .and_then(Value::as_i64)
            {
                user_id = Some(id);
            }
        }
    }

    match (token, user_id) {
        (Some(t), Some(id)) => Ok((t, id)),
        _ => Err(bad_gateway(
            "Tricount session response did not contain token and user id",
        )),
    }
}

fn extract_membership_name(value: &Value) -> Option<String> {
    let inner = value
        .get("RegistryMembershipNonUser")
        .or_else(|| value.get("RegistryMembershipUser"))
        .unwrap_or(value);
    let alias = inner.get("alias")?;
    alias
        .get("display_name")
        .and_then(Value::as_str)
        .or_else(|| {
            alias
                .get("pointer")
                .and_then(|p| p.get("name"))
                .and_then(Value::as_str)
        })
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn parse_decimal(value: &Value) -> Option<Decimal> {
    if let Some(s) = value.as_str() {
        s.trim().parse::<Decimal>().ok()
    } else if let Some(n) = value.as_i64() {
        Some(Decimal::from(n))
    } else {
        value.to_string().trim().parse::<Decimal>().ok()
    }
}

fn parse_entry_date(entry: &Value) -> Option<NaiveDate> {
    for key in ["date", "created", "updated"] {
        if let Some(raw) = entry.get(key).and_then(Value::as_str) {
            let prefix = raw.trim().get(..10)?;
            if let Ok(date) = NaiveDate::parse_from_str(prefix, "%Y-%m-%d") {
                return Some(date);
            }
        }
    }
    None
}

fn registry_of(answer: &Value) -> AppResult<&Value> {
    answer
        .get("Response")
        .and_then(Value::as_array)
        .and_then(|items| items.iter().find_map(|item| item.get("Registry")))
        .ok_or_else(|| AppError::NotFound("Tricount registry not found".to_owned()))
}

fn registry_currency(registry: &Value) -> String {
    registry
        .get("currency")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_uppercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "EUR".to_owned())
}

fn entry_uuid(entry: &Value) -> Option<String> {
    entry
        .get("uuid")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| Some(entry.get("id")?.as_i64()?.to_string()))
}

/// `None` for a deleted entry, or one without an identifier or a date.
fn parse_entry(entry: &Value, registry_currency: &str) -> Option<ParsedEntry> {
    if entry
        .get("status")
        .and_then(Value::as_str)
        .is_some_and(|s| s.eq_ignore_ascii_case("DELETED"))
    {
        return None;
    }
    let external_uuid = entry_uuid(entry)?;
    let entry_date = parse_entry_date(entry)?;
    let entry_type = entry
        .get("type_transaction")
        .or_else(|| entry.get("type"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_uppercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "NORMAL".to_owned());
    let description = entry
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Tricount")
        .to_owned();
    let amount_obj = entry.get("amount");
    let total_amount = amount_obj
        .and_then(|a| a.get("value"))
        .and_then(parse_decimal)
        .map(|d| d.abs())
        .unwrap_or(Decimal::ZERO);
    let entry_currency = amount_obj
        .and_then(|a| a.get("currency"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_uppercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| registry_currency.to_owned());
    let payer_name = entry
        .get("membership_owned")
        .and_then(extract_membership_name)
        .unwrap_or_default();

    let mut allocations = Vec::new();
    if let Some(raw_allocs) = entry.get("allocations").and_then(Value::as_array) {
        for a in raw_allocs {
            let Some(member_name) = a.get("membership").and_then(extract_membership_name) else {
                continue;
            };
            let share_amount = a
                .get("amount")
                .and_then(|v| v.get("value"))
                .and_then(parse_decimal)
                .map(|d| d.abs())
                .unwrap_or(Decimal::ZERO);
            allocations.push(ParsedAllocation {
                member_name,
                share_amount,
            });
        }
    }

    Some(ParsedEntry {
        external_uuid,
        entry_date,
        entry_type,
        description,
        payer_name,
        total_amount,
        currency: entry_currency,
        allocations,
    })
}

fn parse_registry_response(public_key: &str, value: &Value) -> AppResult<ParsedRegistry> {
    let registry = registry_of(value)?;

    let title = registry
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Tricount")
        .to_owned();

    let currency = registry_currency(registry);

    let mut members = Vec::new();
    let mut seen_members = HashSet::new();
    if let Some(raw_memberships) = registry.get("memberships").and_then(Value::as_array) {
        for m in raw_memberships {
            if let Some(name) = extract_membership_name(m)
                && seen_members.insert(normalize_alias(&name))
            {
                members.push(name);
            }
        }
    }

    let entries = registry
        .get("all_registry_entry")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|raw| parse_entry(raw.get("RegistryEntry").unwrap_or(raw), &currency))
        .collect();

    Ok(ParsedRegistry {
        public_key: public_key.to_owned(),
        title,
        currency,
        members,
        entries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_public_key_accepts_urls_and_raw_keys_and_rejects_ssrf() {
        assert_eq!(
            extract_public_key("https://tricount.com/AbCdEf123456").unwrap(),
            "AbCdEf123456"
        );
        assert_eq!(
            extract_public_key("https://www.tricount.com/AbCdEf_12-34/?lang=fr").unwrap(),
            "AbCdEf_12-34"
        );
        assert_eq!(
            extract_public_key("tricount.com/XyZ987654321").unwrap(),
            "XyZ987654321"
        );
        assert_eq!(
            extract_public_key("  AbCdEf123456  ").unwrap(),
            "AbCdEf123456"
        );

        assert!(extract_public_key("").is_err());
        assert!(extract_public_key("short").is_err());
        assert!(extract_public_key("https://evil.example/AbCdEf123456").is_err());
        assert!(extract_public_key("https://tricount.com/a/b/c").is_err());
        assert!(extract_public_key("http://127.0.0.1:8080/AbCdEf123456").is_err());
        assert!(extract_public_key("bad key!@#").is_err());
    }

    #[test]
    fn parse_registry_extracts_members_and_allocations() {
        let payload = json!({
            "Response": [{
                "Registry": {
                    "title": "Household Expenses",
                    "currency": "EUR",
                    "memberships": [
                        { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                        { "RegistryMembershipUser": { "alias": { "display_name": "Bob" } } }
                    ],
                    "all_registry_entry": [
                        {
                            "RegistryEntry": {
                                "uuid": "entry-1",
                                "date": "2026-01-10 00:00:00.000000",
                                "type_transaction": "NORMAL",
                                "description": "Groceries",
                                "amount": { "value": "-23.45", "currency": "EUR" },
                                "membership_owned": {
                                    "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } }
                                },
                                "allocations": [
                                    {
                                        "membership": { "RegistryMembershipNonUser": { "alias": { "display_name": "Alice" } } },
                                        "amount": { "value": "-15.95", "currency": "EUR" }
                                    },
                                    {
                                        "membership": { "RegistryMembershipUser": { "alias": { "display_name": "Bob" } } },
                                        "amount": { "value": "-7.50", "currency": "EUR" }
                                    }
                                ]
                            }
                        }
                    ]
                }
            }]
        });

        let parsed = parse_registry_response("TestKey1234", &payload).unwrap();
        assert_eq!(parsed.title, "Household Expenses");
        assert_eq!(parsed.currency, "EUR");
        assert_eq!(parsed.members, vec!["Alice", "Bob"]);
        assert_eq!(parsed.entries.len(), 1);
        let e = &parsed.entries[0];
        assert_eq!(e.total_amount.to_string(), "23.45");
        let (self_share, other_share) = e.shares_for("alice");
        assert_eq!(self_share.to_string(), "15.95");
        assert_eq!(other_share.to_string(), "7.50");
    }

    #[test]
    fn a_corrected_entry_keeps_everything_but_its_amounts() {
        let d = |s: &str| s.parse::<Decimal>().unwrap();
        let part = |uuid: &str, value: &str, kind: &str, ratio: Value| {
            json!({
                "membership": { "RegistryMembershipNonUser": { "id": 1, "uuid": uuid } },
                "amount": { "currency": "EUR", "value": value },
                "type": kind,
                "share_ratio": ratio,
            })
        };
        let entry = json!({
            "id": 5, "uuid": "entry-1", "status": "ACTIVE", "type": "MANUAL",
            "type_transaction": "NORMAL", "description": " Example ",
            "date": "2026-01-10 16:57:04.017000",
            "amount": { "currency": "EUR", "value": "-30.00" },
            "amount_local": { "currency": "EUR", "value": "-30.00" },
            "exchange_rate": "1.00000",
            "membership_owned": { "RegistryMembershipUser": { "id": 1, "uuid": "m-1" } },
            "allocations": [
                part("m-1", "-10.00", "RATIO", json!(1)),
                part("m-2", "-10.00", "AMOUNT", json!(null)),
                part("m-3", "-10.00", "RATIO", json!(1)),
                part("m-4", "0.00", "AMOUNT", json!(null)),
            ],
            "category": "OTHER", "category_custom": "Example category",
            "attachment": [{ "id": 77, "urls": [] }],
        });
        let write = |entry: &Value, known: &str, total: &str| {
            corrected_entry(entry, "EUR", d(known), d(total))
        };
        // 10.01 in three: the cent too many comes off the last one who takes part.
        let body = entry_body(&write(&entry, "30", "10.01").unwrap()).unwrap();
        assert_eq!(
            body,
            json!({
                "description": " Example ",
                "amount": { "currency": "EUR", "value": "-10.01" },
                "membership_uuid_owner": "m-1",
                "allocations": [
                    { "membership_uuid": "m-1", "amount": { "currency": "EUR", "value": "-3.34" }, "type": "RATIO", "share_ratio": 1 },
                    { "membership_uuid": "m-2", "amount": { "currency": "EUR", "value": "-3.34" }, "type": "AMOUNT" },
                    { "membership_uuid": "m-3", "amount": { "currency": "EUR", "value": "-3.33" }, "type": "RATIO", "share_ratio": 1 },
                    { "membership_uuid": "m-4", "amount": { "currency": "EUR", "value": "0.00" }, "type": "AMOUNT" },
                ],
                "type_transaction": "NORMAL",
                "status": "ACTIVE",
                "date": "2026-01-10 16:57:04.017000",
                "category": "OTHER",
                "category_custom": "Example category",
                "attachment": [{ "id": 77 }],
            })
        );

        for (key, value) in [
            ("type_transaction", json!("BALANCE")),
            ("type_transaction", json!("INCOME")),
            ("status", json!("DELETED")),
            ("exchange_rate", json!("1.0834")),
            ("amount", json!({ "currency": "USD", "value": "-30.00" })),
            (
                "amount_local",
                json!({ "currency": "USD", "value": "-32.50" }),
            ),
        ] {
            let mut other = entry.clone();
            other[key] = value;
            let refused = write(&other, "30", "10").unwrap_err();
            assert!(
                matches!(refused, AppError::BadRequest(_)),
                "{key}: {refused}"
            );
        }
        // Edited in Tricount since the last sync.
        assert!(write(&entry, "29.99", "10").is_err());
        let mut plain = entry;
        for key in ["category_custom", "attachment", "category"] {
            plain[key] = Value::Null;
        }
        let body = entry_body(&write(&plain, "30", "60").unwrap()).unwrap();
        for key in [
            "category_custom",
            "attachment",
            "category",
            "type",
            "uuid",
            "id",
        ] {
            assert!(body.get(key).is_none(), "{key}");
        }
        // An attachment that cannot be sent back would be lost.
        plain["attachment"] = json!([{ "unknown": 1 }]);
        assert!(entry_body(&plain).is_none());
    }
}
