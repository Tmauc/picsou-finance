//! The charges worth a second look: the same amount taken twice within a few days, and a purchase
//! far above what its category usually costs. Nothing is stored but what the member dismissed.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use axum::extract::State;
use axum::http::StatusCode;
use chrono::{Days, Months, NaiveDate};
use regex::Regex;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use super::detection::median_amount;
use super::lens::{Lens, Perimeter};
use super::params::Params;
use super::repo::{self, Refs};
use super::{categorization, jdec};
use crate::AppState;
use crate::auth::Auth;
use crate::error::{AppError, AppResult};
use crate::http::json::{Errors, Json, Validate};
use crate::ledger::access;
use crate::ledger::decimal::{HALF_UP, set_scale};
use crate::ledger::manual_transactions::TransactionResponse;
use crate::ledger::model::{CategoryKind, Transaction};
use crate::ledger::transactions;
use crate::routes::Routes;

/// How far back a charge is still worth a check. The medians read twelve months.
const REVIEW_DAYS: u64 = 90;
const BASELINE_MONTHS: u32 = 12;
/// Two charges this close may be one taken twice.
const DUPLICATE_DAYS: i64 = 3;
const DUPLICATE_GAP: Decimal = Decimal::from_parts(5, 0, 0, false, 2);
const OUTLIER_MIN_AMOUNT: Decimal = Decimal::from_parts(50, 0, 0, false, 0);
/// 2.5 times the median of the category.
const OUTLIER_RATIO: Decimal = Decimal::from_parts(25, 0, 0, false, 1);
/// Fewer expenses than this say nothing about what a category usually costs.
const OUTLIER_MIN_EXPENSES: usize = 4;

pub fn register(routes: &mut Routes) {
    routes
        .get("/api/budget/anomalies", anomalies)
        .post("/api/budget/anomalies/dismiss", dismiss);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AnomalyKind {
    Duplicate,
    Outlier,
}

impl AnomalyKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Duplicate => "DUPLICATE",
            Self::Outlier => "OUTLIER",
        }
    }
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnomalyResponse {
    pub kind: AnomalyKind,
    /// What [`dismiss`] takes back: the ids of the transactions, so a new charge is a new anomaly.
    pub fingerprint: String,
    pub transaction: TransactionResponse,
    /// The earlier charge a duplicate repeats (kept for backwards compatibility).
    pub duplicate_of: Option<TransactionResponse>,
    /// The earlier twin transaction a duplicate repeats.
    pub duplicate_transaction: Option<TransactionResponse>,
    /// What an outlier's category usually costs, over twelve months.
    #[serde(with = "jdec::option")]
    pub category_median: Option<Decimal>,
}

/// Payment channel inferred from a bank label so incompatible operations (e.g. an instant transfer
/// vs a card payment) are never paired as duplicates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OperationKind {
    Card,
    Transfer,
    DirectDebit,
    Withdrawal,
    Check,
    Unknown,
}

/// Masked card numbers (e.g. `4970******1234`, `4970XXXX1234`, `****1234`, `XXXX1234`).
static MASKED_CARD_RX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i-u)\b(?:[0-9]{2,}[*x]{2,}[0-9]*|[*x]{2,}[0-9]{2,})\b")
        .expect("valid masked card regex")
});

/// Date fragments like `01/12/2026`, `01.12.26`, `2026-12-01`, `01/12`.
static DATE_FRAGMENT_RX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u)\b[0-9]{1,4}[./-][0-9]{1,2}(?:[./-][0-9]{1,4})?\b")
        .expect("valid date fragment regex")
});

/// Known payment aggregator prefixes written as `<PROCESSOR> *<MERCHANT>`.
const PROCESSOR_PREFIXES: &[&str] = &[
    "sumup", "paypal", "zettle", "izettle", "sq", "square", "stripe", "adyen", "mollie", "lmw",
    "crv", "wp", "sp", "fs", "pyp",
];

/// Glued payment-processor prefixes attached directly to a merchant name (e.g. `LMWSNCF`).
const GLUED_PROCESSORS: &[&str] = &["lmw"];

/// Banking boilerplate, currencies, TLDs, country codes, legal forms, and grammar stop words
/// stripped when extracting the normalized merchant / beneficiary identity.
const NOISE_WORDS: &[&str] = &[
    // Banking operation prefixes & channel labels
    "paiement",
    "cb",
    "psc",
    "carte",
    "bancaire",
    "achat",
    "facture",
    "vir",
    "virement",
    "virements",
    "inst",
    "instant",
    "instantane",
    "sepa",
    "permanent",
    "recu",
    "emis",
    "wero",
    "paylib",
    "prlv",
    "prelevement",
    "prelevements",
    "retrait",
    "dab",
    "cheque",
    "chq",
    "tip",
    "debit",
    "credit",
    "cotisation",
    "commission",
    "remise",
    "operation",
    "solde",
    "direct",
    "lastschrift",
    "adeudo",
    "card",
    "purchase",
    "payment",
    "payments",
    "transfer",
    "withdrawal",
    "atm",
    "pos",
    "tpe",
    "ref",
    "reference",
    "motif",
    "libelle",
    "lib",
    "num",
    "numero",
    "no",
    "frais",
    "eur",
    "euro",
    "euros",
    "usd",
    "gbp",
    "chf",
    // Web, billing, TLDs, country codes, legal forms
    "com",
    "fr",
    "eu",
    "net",
    "org",
    "co",
    "uk",
    "gb",
    "de",
    "es",
    "it",
    "be",
    "nl",
    "ch",
    "lu",
    "lux",
    "ie",
    "irl",
    "us",
    "usa",
    "www",
    "http",
    "https",
    "bill",
    "billing",
    "online",
    "web",
    "pay",
    "app",
    "sas",
    "sarl",
    "sasu",
    "eurl",
    "sa",
    "ltd",
    "inc",
    "gmbh",
    "bv",
    "plc",
    "srl",
    "cie",
    "france",
    "cedex",
    // Grammar stop words
    "du",
    "de",
    "des",
    "le",
    "la",
    "les",
    "un",
    "une",
    "au",
    "aux",
    "et",
    "en",
    "ou",
    "sur",
    "par",
    "pour",
    "chez",
    "avec",
    "sans",
    "the",
    "of",
    "and",
    "for",
    "to",
    "in",
    "on",
    "at",
    "by",
];

/// City / location words that frequently appear in card labels (`PAIEMENT CB 0112 PARIS ...`)
/// and must never by themselves link two unrelated merchants.
const CITY_WORDS: &[&str] = &[
    "paris",
    "lyon",
    "marseille",
    "toulouse",
    "nice",
    "nantes",
    "montpellier",
    "strasbourg",
    "bordeaux",
    "lille",
    "rennes",
    "reims",
    "saint",
    "st",
    "colombes",
    "neuilly",
    "boulogne",
    "levallois",
    "courbevoie",
    "nanterre",
    "versailles",
    "london",
    "dublin",
    "amsterdam",
    "luxembourg",
    "berlin",
    "madrid",
];

/// Generic shop/category words: kept in exact single-word matching (`GARAGE` == `Garage`), but
/// insufficient on their own to prove two multi-word merchants are the same (e.g. `BOULANGERIE
/// MARTIN` vs `BOULANGERIE DUPONT`).
const GENERIC_MERCHANT_WORDS: &[&str] = &[
    "boulangerie",
    "patisserie",
    "pharmacie",
    "restaurant",
    "brasserie",
    "bistrot",
    "cafe",
    "bar",
    "hotel",
    "tabac",
    "presse",
    "parking",
    "station",
    "essence",
    "supermarche",
    "marche",
    "magasin",
    "epicerie",
    "boucherie",
    "coiffeur",
    "pressing",
    "cinema",
    "librairie",
    "fleuriste",
    "garage",
    "atelier",
    "maison",
    "store",
    "shop",
    "market",
    "express",
    "city",
    "center",
    "centre",
    "group",
    "groupe",
    "service",
    "services",
    "international",
    "distribution",
    "telecom",
    "mobile",
    "banque",
    "assurance",
    "mutuelle",
    "sante",
    "voyage",
    "voyages",
    "transport",
    "club",
    "sport",
];

/// Prefixes of short/long banking reference codes when immediately followed by digits.
const REF_PREFIXES: &[&str] = &[
    "payweb", "ref", "id", "no", "num", "cb", "tx", "txn", "pos", "tpe", "aut", "auth", "e2e",
    "fr", "x", "n",
];

pub(crate) fn ascii_tokens(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for ch in input.nfd() {
        if unicode_normalization::char::is_combining_mark(ch) {
            continue;
        }
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            current.push(lower);
        } else if !current.is_empty() {
            out.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// Whether the label is that of a card payment: stricter than [`classify_operation_kind`], which
/// also takes the settlement of a deferred-debit card or `Paiement à <someone>` for one. The Swile
/// complement, `Transaction carte : Swile` at Sumeria, moves money to the voucher side: left out.
pub(crate) fn is_card_payment(tx: &Transaction) -> bool {
    let tokens = ascii_tokens(&tx.description);
    let words: Vec<&str> = tokens.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["transaction", "carte", rest @ ..] => !rest.contains(&"swile"),
        _ if words.iter().any(|w| ["differe", "differes"].contains(w)) => false,
        ["cb" | "carte", ..] | ["achat", "cb", ..] => true,
        _ => words
            .windows(2)
            .any(|w| matches!(w, ["paiement", "cb" | "psc" | "carte"])),
    }
}

fn classify_operation_kind(tx: &Transaction) -> OperationKind {
    let mut tokens = ascii_tokens(&tx.description);
    if tokens.is_empty()
        && let Some(cp) = tx.counterparty.as_deref()
    {
        tokens = ascii_tokens(cp);
    }
    if tokens.is_empty() {
        return OperationKind::Unknown;
    }

    let has = |w: &str| tokens.iter().any(|t| t == w);
    let has_pair = |a: &str, b: &str| tokens.windows(2).any(|w| w[0] == a && w[1] == b);
    let starts_with = |w: &str| tokens.first().is_some_and(|t| t == w);

    // Order matters: withdrawals/direct debits/transfers can mention "carte" or "paiement".
    if has("retrait") || has("dab") || starts_with("atm") {
        OperationKind::Withdrawal
    } else if has("prlv")
        || has("prelevement")
        || has("prelevements")
        || has("lastschrift")
        || has_pair("direct", "debit")
    {
        OperationKind::DirectDebit
    } else if has("vir") || has("virement") || has("virements") || has("wero") || has("paylib") {
        OperationKind::Transfer
    } else if has("cheque") || has("chq") {
        OperationKind::Check
    } else if has_pair("paiement", "cb")
        || has_pair("paiement", "psc")
        || has_pair("paiement", "carte")
        || has_pair("achat", "cb")
        || has_pair("facture", "carte")
        || has_pair("par", "carte")
        || tokens.iter().any(|t| t.starts_with("payweb"))
        || starts_with("cb")
        || starts_with("carte")
        || starts_with("psc")
        || starts_with("paiement")
    {
        OperationKind::Card
    } else {
        OperationKind::Unknown
    }
}

fn compatible_operation_kinds(a: OperationKind, b: OperationKind) -> bool {
    a == b || a == OperationKind::Unknown || b == OperationKind::Unknown
}

fn strip_known_processor_prefix(s: &str) -> &str {
    if let Some((head, tail)) = s.rsplit_once('*') {
        let trimmed_tail = tail.trim();
        if !trimmed_tail.is_empty() {
            let head_tokens = ascii_tokens(head);
            if head_tokens
                .last()
                .is_some_and(|last| PROCESSOR_PREFIXES.contains(&last.as_str()))
            {
                return trimmed_tail;
            }
        }
    }
    s
}

fn is_reference_code(token: &str) -> bool {
    if token.starts_with("payweb") || token.chars().all(|c| c == 'x') {
        return true;
    }
    let digits = token.bytes().filter(u8::is_ascii_digit).count();
    if digits == 0 {
        return false;
    }
    let letters = token.bytes().filter(u8::is_ascii_alphabetic).count();
    if letters == 0 {
        return true;
    }
    if digits >= 3 || (digits >= 2 && letters <= 3) {
        return true;
    }
    REF_PREFIXES.iter().any(|prefix| {
        token.strip_prefix(prefix).is_some_and(|rest| {
            !rest.is_empty() && rest.bytes().next().is_some_and(|b| b.is_ascii_digit())
        })
    })
}

fn strip_glued_processor(token: &str) -> &str {
    for prefix in GLUED_PROCESSORS {
        if let Some(rest) = token.strip_prefix(prefix)
            && rest.len() >= 3
            && rest.bytes().take(3).all(|b| b.is_ascii_alphabetic())
        {
            return rest;
        }
    }
    token
}

fn extract_merchant_tokens(raw: &str) -> Vec<String> {
    let without_card = MASKED_CARD_RX.replace_all(raw, " ");
    let without_proc = strip_known_processor_prefix(without_card.trim());
    let without_dates = DATE_FRAGMENT_RX.replace_all(without_proc, " ");
    // Fold apostrophes: French elisions (`l'atelier`, `d'or`) split on the apostrophe while
    // possessive/embedded apostrophes (`McDonald's`) glue together so `mcdonalds` matches.
    let mut cleaned = String::with_capacity(without_dates.len());
    let chars: Vec<char> = without_dates.chars().collect();
    for (idx, &ch) in chars.iter().enumerate() {
        if matches!(ch, '\'' | '\u{2019}' | '`') {
            let prev_is_single_letter = idx >= 1
                && chars[idx - 1].is_alphabetic()
                && (idx < 2 || !chars[idx - 2].is_alphabetic());
            if prev_is_single_letter {
                cleaned.push(' ');
            }
        } else {
            cleaned.push(ch);
        }
    }

    let mut seen = HashSet::new();
    let mut tokens = Vec::new();
    for raw_token in ascii_tokens(&cleaned) {
        let token = strip_glued_processor(&raw_token);
        if token.len() < 2 || is_reference_code(token) || NOISE_WORDS.contains(&token) {
            continue;
        }
        if seen.insert(token.to_owned()) {
            tokens.push(token.to_owned());
        }
    }
    tokens
}

fn is_city_word(token: &str) -> bool {
    CITY_WORDS.contains(&token)
}

fn is_generic_merchant_word(token: &str) -> bool {
    is_city_word(token) || GENERIC_MERCHANT_WORDS.contains(&token)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MerchantIdentity {
    tokens: Vec<String>,
}

impl MerchantIdentity {
    fn of_transaction(tx: &Transaction) -> Self {
        let mut seen = HashSet::new();
        let mut tokens = Vec::new();
        for source in [Some(tx.description.as_str()), tx.counterparty.as_deref()]
            .into_iter()
            .flatten()
        {
            for token in extract_merchant_tokens(source) {
                if seen.insert(token.clone()) {
                    tokens.push(token);
                }
            }
        }
        if tokens.is_empty()
            && let Some(label) = tx.merchant_label.as_deref()
        {
            for token in extract_merchant_tokens(label) {
                if seen.insert(token.clone()) {
                    tokens.push(token);
                }
            }
        }
        Self { tokens }
    }

    fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }

    fn only_cities(&self) -> bool {
        !self.tokens.is_empty() && self.tokens.iter().all(|t| is_city_word(t))
    }

    fn normalized(&self) -> String {
        self.tokens.join(" ")
    }

    fn joined(&self) -> String {
        self.tokens.concat()
    }

    fn matches(&self, other: &Self) -> bool {
        if self.is_empty() || other.is_empty() {
            return false;
        }
        if self.only_cities() || other.only_cities() {
            return false;
        }

        // Exact normalized merchant match (covers short brands like "edf", "ovh" and single-word
        // merchants like "garage").
        if self.normalized() == other.normalized() {
            return true;
        }

        // Glued vs spaced spelling ("sncf connect" == "sncfconnect").
        let joined_a = self.joined();
        let joined_b = other.joined();
        if joined_a.len() >= 4 && joined_a == joined_b {
            return true;
        }

        // Significant token overlap on tokens of at least 3 chars.
        let set_a: HashSet<&str> = self
            .tokens
            .iter()
            .map(String::as_str)
            .filter(|t| t.len() >= 3)
            .collect();
        let set_b: HashSet<&str> = other
            .tokens
            .iter()
            .map(String::as_str)
            .filter(|t| t.len() >= 3)
            .collect();
        if set_a.is_empty() || set_b.is_empty() {
            return false;
        }

        let common: Vec<&str> = set_a.intersection(&set_b).copied().collect();
        if common.is_empty() {
            return false;
        }

        let min_len = set_a.len().min(set_b.len());
        let has_distinctive = common
            .iter()
            .any(|t| t.len() >= 4 && !is_generic_merchant_word(t));
        let has_short_brand = common
            .iter()
            .any(|t| t.len() == 3 && !is_generic_merchant_word(t));

        if min_len == 1 {
            return has_distinctive || (has_short_brand && common.len() == 1);
        }

        common.len() * 2 >= min_len && (has_distinctive || (common.len() >= 2 && has_short_brand))
    }
}

fn merchants_match(a: &Transaction, b: &Transaction) -> bool {
    if let (Some(brand_a), Some(brand_b)) = (a.merchant_brand_id, b.merchant_brand_id) {
        return brand_a == brand_b;
    }
    MerchantIdentity::of_transaction(a).matches(&MerchantIdentity::of_transaction(b))
}

fn is_duplicate_pair(earlier: &Charge<'_>, charge: &Charge<'_>) -> bool {
    earlier.tx.account_id == charge.tx.account_id
        && !charge.amount.is_zero()
        && (earlier.amount > Decimal::ZERO) == (charge.amount > Decimal::ZERO)
        && (earlier.amount - charge.amount).abs() <= DUPLICATE_GAP
        && compatible_operation_kinds(
            classify_operation_kind(earlier.tx),
            classify_operation_kind(charge.tx),
        )
        && merchants_match(earlier.tx, charge.tx)
}

/// A row with what the bank booked, in euros.
struct Charge<'a> {
    tx: &'a Transaction,
    amount: Decimal,
}

/// Each charge with the nearest earlier one it repeats, rows being in date order.
fn duplicates<'a>(charges: &'a [Charge<'a>]) -> Vec<(&'a Charge<'a>, &'a Charge<'a>)> {
    charges
        .iter()
        .enumerate()
        .filter_map(|(i, charge)| {
            let earlier = charges[..i]
                .iter()
                .rev()
                .take_while(|e| (charge.tx.date - e.tx.date).num_days() <= DUPLICATE_DAYS)
                .find(|e| is_duplicate_pair(e, charge))?;
            Some((charge, earlier))
        })
        .collect()
}

/// The expenses far above the median of their category, with that median.
fn outliers<'a>(charges: &'a [Charge<'a>], refs: &Refs) -> Vec<(&'a Charge<'a>, Decimal)> {
    let mut by_category: HashMap<i64, Vec<&Charge>> = HashMap::new();
    for charge in charges.iter().filter(|c| c.amount < Decimal::ZERO) {
        if let Some(category) = refs.category(charge.tx) {
            by_category.entry(category.id).or_default().push(charge);
        }
    }
    by_category
        .into_values()
        .filter(|expenses| expenses.len() >= OUTLIER_MIN_EXPENSES)
        .flat_map(|expenses| {
            let amounts: Vec<Decimal> = expenses.iter().map(|c| c.amount.abs()).collect();
            let median = set_scale(median_amount(&amounts), 2, HALF_UP);
            expenses
                .into_iter()
                .filter(move |c| {
                    let spent = c.amount.abs();
                    spent >= OUTLIER_MIN_AMOUNT && spent > median * OUTLIER_RATIO
                })
                .map(move |c| (c, median))
        })
        .collect()
}

async fn dismissed(state: &AppState, member_id: i64) -> sqlx::Result<HashSet<(String, String)>> {
    let rows: Vec<(String, String)> = crate::db::query_as(
        "SELECT kind, fingerprint FROM budget_anomaly_dismissal WHERE member_id = $1",
    )
    .bind(member_id)
    .fetch_all(&state.db)
    .await?;
    Ok(rows.into_iter().collect())
}

/// The anomalies of the last [`REVIEW_DAYS`] the member has not dismissed, newest first.
pub async fn list_for(
    state: &AppState,
    member_id: i64,
    lens: Lens,
) -> AppResult<Vec<AnomalyResponse>> {
    let today = state.clock.today();
    let from = today
        .checked_sub_months(Months::new(BASELINE_MONTHS))
        .unwrap_or(NaiveDate::MIN);
    let since = today
        .checked_sub_days(Days::new(REVIEW_DAYS))
        .unwrap_or(NaiveDate::MIN);
    let perimeter = Perimeter::load(&state.db, member_id, lens).await?;
    // Whole rows are shown here, and those of a co-owned investment stay its owner's.
    let account_ids: Vec<i64> = perimeter
        .accounts
        .iter()
        .filter(|a| a.member_id == member_id || access::is_bank_account(a))
        .map(|a| a.id)
        .collect();
    let bridge = perimeter.categories(state, member_id).await?;
    let mut rows = repo::accounts_between(&state.db, &account_ids, from, today).await?;
    for row in &mut rows {
        row.category_id = row.category_id.map(|id| bridge.own(id));
    }
    let refs = Refs::load(&state.db, &rows).await?;
    rows.retain(|tx| {
        refs.category(tx)
            .is_none_or(|c| c.kind != CategoryKind::Transfer)
    });
    let mut charges = Vec::with_capacity(rows.len());
    for tx in &rows {
        let prices = &*state.ledger.prices;
        let counted = perimeter.counted(tx.id, tx.amount);
        let amount = repo::amount_in_eur(prices, today, counted, &tx.native_currency).await;
        charges.push(Charge { tx, amount });
    }

    let kb = state.ledger.knowledge_base(&state.db).await?;
    let shown = |tx: &Transaction| refs.response(tx).map(|r| r.with_resolved_brand(&kb));
    let repeated = duplicates(&charges)
        .into_iter()
        .filter_map(|(charge, earlier)| {
            let twin = shown(earlier.tx)?;
            Some(AnomalyResponse {
                kind: AnomalyKind::Duplicate,
                fingerprint: duplicate_fingerprint(charge.tx.id, earlier.tx.id),
                transaction: shown(charge.tx)?,
                duplicate_of: Some(twin.clone()),
                duplicate_transaction: Some(twin),
                category_median: None,
            })
        });
    let unusual = outliers(&charges, &refs)
        .into_iter()
        .filter_map(|(charge, median)| {
            Some(AnomalyResponse {
                kind: AnomalyKind::Outlier,
                fingerprint: charge.tx.id.to_string(),
                transaction: shown(charge.tx)?,
                duplicate_of: None,
                duplicate_transaction: None,
                category_median: Some(median),
            })
        });
    let dismissed = dismissed(state, member_id).await?;
    let mut found: Vec<AnomalyResponse> = repeated
        .chain(unusual)
        .filter(|a| a.transaction.date >= since)
        .filter(|a| !dismissed.contains(&(a.kind.as_str().to_owned(), a.fingerprint.clone())))
        .collect();
    found.sort_by_key(|a| {
        (
            std::cmp::Reverse((a.transaction.date, a.transaction.id)),
            a.kind.as_str(),
        )
    });
    Ok(found)
}

async fn anomalies(
    State(state): State<AppState>,
    auth: Auth,
    params: Params,
) -> AppResult<axum::Json<Vec<AnomalyResponse>>> {
    Ok(axum::Json(
        list_for(&state, auth.member_id, params.lens()?).await?,
    ))
}

fn duplicate_fingerprint(a: i64, b: i64) -> String {
    format!("{}-{}", a.min(b), a.max(b))
}

#[derive(Debug, Clone, Deserialize)]
pub struct DismissRequest {
    pub kind: AnomalyKind,
    pub fingerprint: String,
}

impl DismissRequest {
    /// The transactions it names, None when the list never gave such a fingerprint.
    fn transaction_ids(&self) -> Option<Vec<i64>> {
        let ids: Vec<i64> = self
            .fingerprint
            .split('-')
            .map(|id| id.parse().ok())
            .collect::<Option<_>>()?;
        let canonical = match (self.kind, ids.as_slice()) {
            (AnomalyKind::Duplicate, [a, b]) if a != b => duplicate_fingerprint(*a, *b),
            (AnomalyKind::Outlier, [id]) => id.to_string(),
            _ => return None,
        };
        (canonical == self.fingerprint).then_some(ids)
    }
}

impl Validate for DismissRequest {
    fn validate(&self, errors: &mut Errors) {
        if self.transaction_ids().is_none() {
            let message = errors.default_message("must be valid", "doit être valide");
            errors.add("fingerprint", message);
        }
    }
}

/// Marks an anomaly as legitimate for this member. Dismissing it again changes nothing.
async fn dismiss(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<DismissRequest>,
) -> AppResult<StatusCode> {
    let ids = req.transaction_ids().unwrap_or_default();
    let mut conn = state.db.begin().await?;
    let accounts = transactions::accounts_of(&mut conn, &ids).await?;
    if accounts.len() != ids.len() {
        return Err(categorization::transaction_not_found());
    }
    for account_id in accounts {
        access::require_readable_transactions(
            &mut crate::db::AsDbHandle::as_handle(&mut conn),
            account_id,
            auth.member_id,
        )
        .await
        .map_err(|e| match e {
            AppError::NotFound(_) => categorization::transaction_not_found(),
            other => other,
        })?;
    }
    crate::db::query(
        "INSERT INTO budget_anomaly_dismissal (member_id, kind, fingerprint, created_at) \
         VALUES ($1, $2, $3, $4) ON CONFLICT (member_id, kind, fingerprint) DO NOTHING",
    )
    .bind(auth.member_id)
    .bind(req.kind.as_str())
    .bind(&req.fingerprint)
    .bind(state.clock.now())
    .execute(&mut conn)
    .await?;
    conn.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use chrono::DateTime;

    use super::*;

    fn sample_tx(
        id: i64,
        date: &str,
        amount: &str,
        description: &str,
        counterparty: Option<&str>,
        brand_id: Option<i64>,
    ) -> Transaction {
        Transaction {
            id,
            account_id: 1,
            date: date.parse().unwrap(),
            description: description.to_owned(),
            amount: amount.parse().unwrap(),
            kind: None,
            category: None,
            category_id: None,
            category_manual: false,
            counterparty: counterparty.map(str::to_owned),
            merchant_label: None,
            merchant_brand_id: brand_id,
            ai_suggested_category_id: None,
            ai_confidence: None,
            external_id: None,
            recurring_series_id: None,
            native_currency: "EUR".to_owned(),
            created_at: DateTime::UNIX_EPOCH,
            is_manual: false,
            budget_neutral: false,
            external_transaction_id: None,
            tx_type: None,
            ticker: None,
            name: None,
            quantity: None,
            price_per_unit: None,
            fees: None,
            personal_share_percent: None,
            personal_share_manual: false,
            is_exceptional: false,
        }
    }

    #[test]
    fn classifies_french_payment_channels() {
        let cases = [
            ("VIR INST WERO ENZO MODENA", OperationKind::Transfer),
            ("VIR SEPA LOYER", OperationKind::Transfer),
            ("PAIEMENT CB APPLE.COM/BILL", OperationKind::Card),
            ("PAIEMENT PSC 0112 BOULANGERIE", OperationKind::Card),
            ("CARTE 4970XXXX1234 NETFLIX", OperationKind::Card),
            ("PAYWEB9876 AMAZON.FR", OperationKind::Card),
            ("PRLV SEPA FREE TELECOM", OperationKind::DirectDebit),
            (
                "RETRAIT DAB 0112 PARIS CARTE 4970",
                OperationKind::Withdrawal,
            ),
            ("CHEQUE 1234567", OperationKind::Check),
            ("GARAGE", OperationKind::Unknown),
        ];
        for (desc, expected) in cases {
            let tx = sample_tx(1, "2026-12-01", "-15.00", desc, None, None);
            assert_eq!(classify_operation_kind(&tx), expected, "{desc}");
        }
    }

    #[test]
    fn normalizes_bank_prefixes_card_masks_dates_and_refs() {
        assert_eq!(
            extract_merchant_tokens("VIR INST WERO ENZO MODENA"),
            vec!["enzo", "modena"]
        );
        assert_eq!(
            extract_merchant_tokens("PAIEMENT CB 0112 APPLE.COM/BILL"),
            vec!["apple"]
        );
        assert_eq!(
            extract_merchant_tokens("CARTE XXXX1234 PAYWEB9821 AMAZON.FR REF8A9B2C"),
            vec!["amazon"]
        );
        assert_eq!(
            extract_merchant_tokens("PAIEMENT PSC 2510 BOULANGERIE DUPONT 75011"),
            vec!["boulangerie", "dupont"]
        );
        assert_eq!(
            extract_merchant_tokens("PRLV SEPA FREE TELECOM 20261201A9B8C"),
            vec!["free", "telecom"]
        );
        assert_eq!(
            extract_merchant_tokens("SUMUP *CAFE L'ATELIER"),
            vec!["cafe", "atelier"]
        );
        assert_eq!(
            extract_merchant_tokens("PAIEMENT CB 0112 LMWSNCF CONNECT"),
            vec!["sncf", "connect"]
        );
    }

    #[test]
    fn never_pairs_wero_transfer_with_apple_card_payment() {
        let wero = sample_tx(
            1,
            "2026-12-01",
            "-15.00",
            "VIR INST WERO ENZO MODENA",
            Some("ENZO MODENA"),
            None,
        );
        let apple = sample_tx(
            2,
            "2026-12-01",
            "-14.99",
            "PAIEMENT CB APPLE.COM/BILL",
            Some("APPLE.COM/BILL"),
            None,
        );
        let charges = [
            Charge {
                tx: &wero,
                amount: wero.amount,
            },
            Charge {
                tx: &apple,
                amount: apple.amount,
            },
        ];
        assert!(duplicates(&charges).is_empty());
    }

    #[test]
    fn rejects_incompatible_channels_even_for_same_merchant() {
        let vir = sample_tx(
            1,
            "2026-12-01",
            "-19.99",
            "VIR SEPA FREE TELECOM",
            None,
            None,
        );
        let prlv = sample_tx(
            2,
            "2026-12-02",
            "-19.99",
            "PRLV SEPA FREE TELECOM",
            None,
            None,
        );
        let cb = sample_tx(
            3,
            "2026-12-02",
            "-19.99",
            "PAIEMENT CB FREE TELECOM",
            None,
            None,
        );
        let dab = sample_tx(
            4,
            "2026-12-02",
            "-19.99",
            "RETRAIT DAB FREE TELECOM",
            None,
            None,
        );
        let charges = [
            Charge {
                tx: &vir,
                amount: vir.amount,
            },
            Charge {
                tx: &prlv,
                amount: prlv.amount,
            },
            Charge {
                tx: &cb,
                amount: cb.amount,
            },
            Charge {
                tx: &dab,
                amount: dab.amount,
            },
        ];
        assert!(duplicates(&charges).is_empty());
    }

    #[test]
    fn rejects_distinct_merchants_sharing_only_city_or_generic_word() {
        let a = sample_tx(
            1,
            "2026-12-01",
            "-15.00",
            "PAIEMENT CB 0112 PARIS MONOPRIX",
            None,
            None,
        );
        let b = sample_tx(
            2,
            "2026-12-01",
            "-14.99",
            "PAIEMENT CB 0112 PARIS FRANPRIX",
            None,
            None,
        );
        let c = sample_tx(
            3,
            "2026-12-01",
            "-4.50",
            "PAIEMENT CB 0112 BOULANGERIE MARTIN",
            None,
            None,
        );
        let d = sample_tx(
            4,
            "2026-12-01",
            "-4.50",
            "PAIEMENT CB 0112 BOULANGERIE DUPONT",
            None,
            None,
        );
        let charges = [
            Charge {
                tx: &a,
                amount: a.amount,
            },
            Charge {
                tx: &b,
                amount: b.amount,
            },
            Charge {
                tx: &c,
                amount: c.amount,
            },
            Charge {
                tx: &d,
                amount: d.amount,
            },
        ];
        assert!(duplicates(&charges).is_empty());
    }

    #[test]
    fn pairs_true_duplicates_across_label_variants_within_five_cents() {
        let pending = sample_tx(1, "2026-12-01", "-14.99", "APPLE.COM/BILL", None, None);
        let unrelated = sample_tx(
            2,
            "2026-12-01",
            "-15.00",
            "VIR INST WERO ENZO MODENA",
            Some("ENZO MODENA"),
            None,
        );
        let booked = sample_tx(
            3,
            "2026-12-02",
            "-15.00",
            "PAIEMENT CB 0112 APPLE.COM/BILL PAYWEB4512",
            None,
            None,
        );
        let charges = [
            Charge {
                tx: &pending,
                amount: pending.amount,
            },
            Charge {
                tx: &unrelated,
                amount: unrelated.amount,
            },
            Charge {
                tx: &booked,
                amount: booked.amount,
            },
        ];
        let pairs = duplicates(&charges);
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].0.tx.id, 3);
        assert_eq!(pairs[0].1.tx.id, 1);
    }

    #[test]
    fn pairs_same_brand_and_rejects_different_known_brands() {
        let apple1 = sample_tx(
            1,
            "2026-12-01",
            "-14.99",
            "PAIEMENT CB APPLE",
            None,
            Some(10),
        );
        let netflix = sample_tx(
            2,
            "2026-12-01",
            "-14.99",
            "PAIEMENT CB NETFLIX",
            None,
            Some(20),
        );
        let apple2 = sample_tx(
            3,
            "2026-12-02",
            "-14.99",
            "CARTE XXXX ITUNES",
            None,
            Some(10),
        );
        let charges = [
            Charge {
                tx: &apple1,
                amount: apple1.amount,
            },
            Charge {
                tx: &netflix,
                amount: netflix.amount,
            },
            Charge {
                tx: &apple2,
                amount: apple2.amount,
            },
        ];
        let pairs = duplicates(&charges);
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].0.tx.id, 3);
        assert_eq!(pairs[0].1.tx.id, 1);
    }
}
