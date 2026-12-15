//! Pure-HTTP Tricount (bunq) API client.
//!
//! Protocol:
//! 1. `POST /v1/session-registry-installation` with a fresh RSA-2048 SPKI public key and random
//!    UUIDv4 `app-id` -> yields `Token.token` and `UserPerson.id`.
//! 2. `GET /v1/user/{user_id}/registry?public_identifier_token={public_key}` authenticated with
//!    `X-Bunq-Client-Authentication: <token>` -> yields the registry title, currency, members,
//!    and entries with per-member allocations.

use std::collections::HashSet;
use std::sync::LazyLock;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::NaiveDate;
use regex::Regex;
use reqwest::Client;
use rsa::pkcs8::EncodePublicKey;
use rsa::{PrivateKey, PublicKey};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

use crate::error::{AppError, AppResult};

fn bad_gateway(detail: impl Into<String>) -> AppError {
    AppError::status(http::StatusCode::BAD_GATEWAY, detail)
}

const USER_AGENT: &str = "com.bunq.tricount.android:RELEASE:9.5.0:6500:ANDROID:15:C";
const RSA_BITS: usize = 2048;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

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

/// Fetches and parses a Tricount registry from `base_url` (production `https://api.tricount.bunq.com`
/// or a mock server URL in tests).
pub async fn fetch_registry(base_url: &str, public_key: &str) -> AppResult<ParsedRegistry> {
    let public_key = extract_public_key(public_key)?;
    let base = base_url.trim_end_matches('/');
    let pub_pem = tokio::task::spawn_blocking(generate_rsa_public_pem)
        .await
        .map_err(AppError::internal)??;

    let app_id = Uuid::new_v4().to_string();
    let client = Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .build()
        .map_err(AppError::internal)?;

    // Step 1: register installation & obtain auth token + user_id.
    let install_resp = client
        .post(format!("{base}/v1/session-registry-installation"))
        .header("User-Agent", USER_AGENT)
        .header("app-id", &app_id)
        .header("X-Bunq-Client-Request-Id", Uuid::new_v4().to_string())
        .header("Content-Type", "application/json")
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

    // Step 2: fetch registry by public_identifier_token.
    let reg_resp = client
        .get(format!("{base}/v1/user/{user_id}/registry"))
        .query(&[("public_identifier_token", public_key.as_str())])
        .header("User-Agent", USER_AGENT)
        .header("app-id", &app_id)
        .header("X-Bunq-Client-Request-Id", Uuid::new_v4().to_string())
        .header("X-Bunq-Client-Authentication", &token)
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

    let reg_json: Value = reg_resp.json().await.map_err(|e| {
        tracing::warn!("Invalid JSON from Tricount registry: {}", e.without_url());
        bad_gateway("Invalid Tricount registry response")
    })?;

    parse_registry_response(&public_key, &reg_json)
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

fn parse_registry_response(public_key: &str, value: &Value) -> AppResult<ParsedRegistry> {
    let items = value
        .get("Response")
        .and_then(Value::as_array)
        .ok_or_else(|| AppError::NotFound("Tricount registry not found".to_owned()))?;

    let registry = items
        .iter()
        .find_map(|item| item.get("Registry"))
        .ok_or_else(|| AppError::NotFound("Tricount registry not found".to_owned()))?;

    let title = registry
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Tricount")
        .to_owned();

    let currency = registry
        .get("currency")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_uppercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "EUR".to_owned());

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

    let mut entries = Vec::new();
    if let Some(raw_entries) = registry.get("all_registry_entry").and_then(Value::as_array) {
        for raw in raw_entries {
            let Some(entry) = raw.get("RegistryEntry").or(Some(raw)) else {
                continue;
            };
            // Skip deleted/cancelled entries if bunq marks them as such.
            if entry
                .get("status")
                .and_then(Value::as_str)
                .is_some_and(|s| s.eq_ignore_ascii_case("DELETED"))
            {
                continue;
            }
            let Some(external_uuid) = entry
                .get("uuid")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    entry
                        .get("id")
                        .and_then(Value::as_i64)
                        .map(|id| id.to_string())
                })
            else {
                continue;
            };
            let Some(entry_date) = parse_entry_date(entry) else {
                continue;
            };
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
                .unwrap_or_else(|| currency.clone());
            let payer_name = entry
                .get("membership_owned")
                .and_then(extract_membership_name)
                .unwrap_or_default();

            let mut allocations = Vec::new();
            if let Some(raw_allocs) = entry.get("allocations").and_then(Value::as_array) {
                for a in raw_allocs {
                    let Some(member_name) = a.get("membership").and_then(extract_membership_name)
                    else {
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

            entries.push(ParsedEntry {
                external_uuid,
                entry_date,
                entry_type,
                description,
                payer_name,
                total_amount,
                currency: entry_currency,
                allocations,
            });
        }
    }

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
}
