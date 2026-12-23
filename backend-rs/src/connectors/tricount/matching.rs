//! 4-pass bank transaction matching for self-paid Tricount entries.
//!
//! - Embedded card dates (`PAIEMENT CB 0212`, `PAIEMENT PSC 2510`, `DU 050621`) are parsed from
//!   `description`. When there is one it is the date of the purchase, and the posted date is ignored.
//! - The sync only offers an expense the card purchases ([`is_purchase`]): no transfer, direct debit
//!   or cash withdrawal. The member can still link those by hand.
//! - A transaction that contradicts an entry is never linked without asking: the entry names a shop
//!   the transaction does not carry, or their kinds of shop have nothing to do with each other. Nor
//!   is a subscription, utility, rent or tax, in any pass. It stays a suggestion.
//! - Pass 1 (Exact): `|bank - total| <= 0.05 EUR` within `±5 days`, or `<= 0.01 EUR` within
//!   `±10 days` (scoring higher for smaller date offsets), for a transaction that agrees with the
//!   entry (shop, word or kind of shop). One that says nothing about it must be exact to the cent,
//!   within `±4 days` and the only one, else the entry is queued for review.
//! - Pass 2 (Safe rounded / partial ticket): `effective_day_diff <= 3 days`,
//!   `bank >= total - 2.00`, `bank <= max(total * 2.5, total + 45.00)`, with a strict guardrail
//!   rejecting subscription/loan candidates and requiring a compatible domain bucket or a common
//!   normalized token of at least 4 characters, plus an unambiguous score margin (>= 10 pts). More
//!   than 10 EUR apart, the same kind of shop is only enough for groceries (a mixed basket).
//! - Pass 3 (Needs review): no silent guessing — queued for 1-click manual linking or ignoring.
//! - Pass 4 (Split payment, [`match_split_payment`]): an expense that no single transaction
//!   explains, paid by a meal voucher plus a bank card (above the 25 EUR daily voucher cap), or
//!   debited twice by the same merchant. The entry must agree with one of the two by the shop, or
//!   with both by the kind of shop; more than 0.05 EUR apart, only the shop will do. It runs once passes 1-3 have seen every entry, so a pair
//!   never takes a transaction that matches another entry on its own.

use std::collections::HashSet;
use std::sync::LazyLock;

use chrono::{Datelike, NaiveDate};
use regex::Regex;
use rust_decimal::Decimal;

use super::swile::Complement;
use unicode_normalization::UnicodeNormalization;

use crate::ledger::decimal::{HALF_UP, set_scale};

/// The part a transaction can play in a split payment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitLeg {
    /// On a budget-only account (meal vouchers).
    Voucher,
    /// On a current or card account that counts in the net worth.
    Bank,
}

#[derive(Debug, Clone)]
pub struct BankCandidate {
    pub tx_id: i64,
    pub account_id: i64,
    pub account_name: String,
    pub date: NaiveDate,
    /// Absolute EUR amount; `raw_amount` has the sign.
    pub abs_amount_eur: Decimal,
    pub raw_amount: Decimal,
    pub native_currency: String,
    pub description: String,
    pub merchant_label: Option<String>,
    pub counterparty: Option<String>,
    pub category_slug: Option<String>,
    pub personal_share_manual: bool,
    /// Its category is an internal transfer.
    pub is_transfer: bool,
    /// None when the transaction can be no part of a split payment (savings account, transfer).
    pub split_leg: Option<SplitLeg>,
    /// A Swile charge with its cancellation: the amounts above are their net.
    pub complement: Option<Complement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitMatch {
    pub tx_ids: [i64; 2],
    pub score: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatchOutcome {
    MatchedExact { tx_id: i64, score: i32 },
    MatchedFuzzy { tx_id: i64, score: i32 },
    NeedsReview,
}

#[derive(Debug, Clone)]
pub struct ScoredCandidate {
    pub tx_id: i64,
    pub score: i32,
}

#[derive(Debug, Clone)]
pub struct SettlementCandidate {
    pub tx_id: i64,
    pub date: NaiveDate,
    /// Signed EUR amount (> 0 for incoming credits, < 0 for outgoing debits).
    pub signed_amount_eur: Decimal,
    pub description: String,
    pub merchant_label: Option<String>,
    pub counterparty: Option<String>,
    pub budget_neutral: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettlementDirection {
    /// Co-payer reimbursed self -> expect incoming credit (`signed_amount_eur > 0`).
    Incoming,
    /// Self reimbursed co-payer -> expect outgoing debit (`signed_amount_eur < 0`).
    Outgoing,
}

/// French bank statement `PAIEMENT CB 0212` / `PAIEMENT PSC 2510` / `CARTE 0212` (`DDMM`).
static EMBEDDED_DDMM_RX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i-u)\b(?:PAIEMENT\s+(?:CB|PSC)|CARTE)\s+(\d{2})(\d{2})\b")
        .expect("valid embedded DDMM regex")
});

/// A label that starts with the purchase date, `0910 CAFE` (`DDMM`).
static LEADING_DDMM_RX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i-u)^\s*(\d{2})(\d{2})\s+[A-Z]").expect("valid leading DDMM regex")
});

/// BNP-style `DU 050621` (`DDMMYY`) or `DU 05/06/21` / `DU 05/06/2021`.
static EMBEDDED_DU_DMY_RX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i-u)\bDU\s+(\d{2})[/.-]?(\d{2})[/.-]?(\d{2,4})\b")
        .expect("valid embedded DU date regex")
});

/// Extracts the real card-purchase date embedded inside French bank descriptions, e.g.:
/// - `PAIEMENT CB  0212 PARIS PICNIC` -> `YYYY-12-02`
/// - `PAIEMENT PSC 2510 ...` -> `YYYY-10-25`
/// - `PAIEMENT CB 3112 ...` posted on `2026-01-06` -> `2025-12-31`
/// - `DU 050621` -> `2021-06-05`
pub fn parse_embedded_card_date(description: &str, posted_date: NaiveDate) -> Option<NaiveDate> {
    // 1. Explicit full date `DU DDMMYY` / `DU DD/MM/YY` / `DU DD/MM/YYYY` (e.g. BNP).
    if let Some(caps) = EMBEDDED_DU_DMY_RX.captures(description) {
        let day: u32 = caps[1].parse().ok()?;
        let month: u32 = caps[2].parse().ok()?;
        let raw_year: i32 = caps[3].parse().ok()?;
        let year = if caps[3].len() == 2 {
            2000 + raw_year
        } else {
            raw_year
        };
        if let Some(dt) = NaiveDate::from_ymd_opt(year, month, day) {
            return Some(dt);
        }
    }

    // 2. Short `DDMM` after `PAIEMENT CB` / `PAIEMENT PSC` / `CARTE`, or at the start of the label.
    // A shop name can start with four digits too: that one has to be shortly before the posted date.
    let short = EMBEDDED_DDMM_RX
        .captures(description)
        .map(|caps| (caps, -45..=45))
        .or_else(|| {
            let caps = LEADING_DDMM_RX.captures(description)?;
            Some((caps, -15..=0))
        });
    if let Some((caps, plausible_days)) = short {
        let day: u32 = caps[1].parse().ok()?;
        let month: u32 = caps[2].parse().ok()?;
        let base_year = posted_date.year();
        let best = [base_year - 1, base_year, base_year + 1]
            .into_iter()
            .filter_map(|y| NaiveDate::from_ymd_opt(y, month, day))
            .min_by_key(|dt| {
                let diff = (*dt - posted_date).num_days();
                // Prefer closest to posted_date; on exact tie prefer date <= posted_date.
                (diff.abs(), i32::from(diff > 0))
            });
        if let Some(dt) = best {
            // Guard against spurious 4-digit numbers far from posted_date.
            if plausible_days.contains(&(dt - posted_date).num_days()) {
                return Some(dt);
            }
        }
    }

    None
}

/// Days between a bank candidate and a Tricount entry: from the card purchase date of the label
/// (`DDMM` / `DDMMYY`) when it has one, else from the posted date.
pub fn effective_day_diff(cand: &BankCandidate, entry_date: NaiveDate) -> i64 {
    let purchased = parse_embedded_card_date(&cand.description, cand.date).unwrap_or(cand.date);
    (purchased - entry_date).num_days().abs()
}

/// Computes `clamp((bank - other_share) / bank * 100, 0, 100)` rounded to 4 decimal places.
pub fn compute_personal_share_percent(bank_abs_eur: Decimal, other_share_eur: Decimal) -> Decimal {
    if bank_abs_eur <= Decimal::ZERO {
        return Decimal::ONE_HUNDRED;
    }
    let personal = (bank_abs_eur - other_share_eur)
        .max(Decimal::ZERO)
        .min(bank_abs_eur);
    let pct = (personal * Decimal::ONE_HUNDRED) / bank_abs_eur;
    set_scale(pct.max(Decimal::ZERO).min(Decimal::ONE_HUNDRED), 4, HALF_UP).normalize()
}

/// ASCII-folded, lowercased alphanumeric normalization (strips diacritics like é -> e).
pub fn normalize_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for ch in input.nfd() {
        if unicode_normalization::char::is_combining_mark(ch) {
            continue;
        }
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_owned()
}

const STOP_WORDS: &[&str] = &[
    "carte",
    "paiement",
    "achat",
    "avec",
    "pour",
    "dans",
    "chez",
    "virement",
    "prlv",
    "sepa",
    "cb",
    "paris",
    "france",
    "euro",
    "euros",
    "tricount",
    "facture",
    "divers",
    "part",
    "frais",
    "remboursement",
    "avance",
];

fn significant_tokens(input: &str) -> HashSet<String> {
    normalize_text(input)
        .split_whitespace()
        .filter(|t| {
            t.len() >= 4 && !STOP_WORDS.contains(t) && !t.chars().all(|c| c.is_ascii_digit())
        })
        .map(str::to_owned)
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DomainBucket {
    Groceries,
    Restaurants,
    Housing,
    Transport,
    Health,
    Leisure,
}

const GROCERIES_KW: &[&str] = &[
    "courses",
    "course",
    "supermarche",
    "hypermarche",
    "carrefour",
    "leclerc",
    "monoprix",
    "franprix",
    "lidl",
    "auchan",
    "intermarche",
    "picard",
    "picnic",
    "biocoop",
    "super u",
    "hyper u",
    "boulangerie",
    "boucherie",
    "marche",
    "epicerie",
    "naturalia",
    "grand frais",
    "aldi",
    "casino",
    "spar",
    "u express",
    "monop",
    "primeur",
    "fromagerie",
    "patisserie",
    "supermarket",
    "groceries",
];

const RESTAURANTS_KW: &[&str] = &[
    "resto",
    "restaurant",
    "deliveroo",
    "uber eats",
    "ubereats",
    "just eat",
    "justeat",
    "mcdo",
    "mcdonalds",
    "burger",
    "pizza",
    "sushi",
    "kebab",
    "cafe",
    "bar",
    "brasserie",
    "dejeuner",
    "diner",
    "repas",
    "bistro",
    "pokawa",
    "thai",
    "ramen",
    "bistrot",
    "traiteur",
    "creperie",
    "pub",
    "verre",
    "apero",
    "brunch",
    "sandwicherie",
    "bakery",
];

const HOUSING_KW: &[&str] = &[
    "logement",
    "brico",
    "leroy",
    "castorama",
    "ikea",
    "maison",
    "appart",
    "meuble",
    "jardin",
    "truffaut",
    "action",
    "gifi",
    "deco",
    "bricorama",
    "weldom",
    "mr bricolage",
    "conforama",
    "but",
    "maisons du monde",
    "hema",
    "dyson",
    "electromenager",
    "darty",
    "boulanger",
];

const TRANSPORT_KW: &[&str] = &[
    "transport",
    "sncf",
    "train",
    "essence",
    "carburant",
    "peage",
    "vinci",
    "autoroute",
    "uber",
    "taxi",
    "ratp",
    "navigo",
    "parking",
    "total",
    "shell",
    "avion",
    "billet",
    "blablacar",
    "velib",
    "bolt",
    "freenow",
    "station",
    "aprr",
    "sanef",
    "ulys",
    "sixt",
    "hertz",
    "europcar",
];

const HEALTH_KW: &[&str] = &[
    "pharmacie",
    "parapharmacie",
    "medecin",
    "sante",
    "docteur",
    "veto",
    "veterinaire",
    "univet",
    "dentiste",
    "optique",
    "lunettes",
    "laboratoire",
    "hopital",
    "clinique",
];

const LEISURE_KW: &[&str] = &[
    "cinema",
    "ugc",
    "pathe",
    "mk2",
    "concert",
    "spectacle",
    "musee",
    "vacances",
    "hotel",
    "airbnb",
    "booking",
    "sport",
    "decathlon",
    "bowling",
    "escape",
    "parc",
    "billetterie",
    "fnac",
    "cultura",
    "livre",
    "librairie",
];

/// Shops an entry can name, each with the ways a bank label spells it.
const BRANDS: &[&[&str]] = &[
    &["amazon", "amzn"],
    &["deliveroo"],
    &["uber"],
    &["just eat", "justeat"],
    &["mcdo", "mcdonald"],
    &["auchan"],
    &["carrefour"],
    &["leclerc"],
    &["intermarche"],
    &["monoprix", "monop"],
    &["franprix"],
    &["lidl"],
    &["aldi"],
    &["picard"],
    &["picnic"],
    &["biocoop"],
    &["naturalia"],
    &["ikea"],
    &["leroy"],
    &["castorama"],
    &["conforama"],
    &["darty"],
    &["decathlon"],
    &["fnac"],
    &["zooplus"],
    &["vinted"],
    &["sncf"],
    &["airbnb"],
];

/// Kinds of shop only the contradiction check knows: streaming, games, sport clubs, florists.
const ELSEWHERE_KW: &[&str] = &[
    "netflix",
    "spotify",
    "disney",
    "steam",
    "boxe",
    "fitness",
    "basic fit",
    "fleurs",
    "fleuriste",
    "interflora",
];

const FORBIDDEN_MERCHANT_KW: &[&str] = &[
    "canal+",
    "canal plus",
    "canalplus",
    "netflix",
    "spotify",
    "disney+",
    "disney plus",
    "amazon prime",
    "free mobile",
    "freebox",
    "sosh",
    "orange",
    "bouygues",
    "sfr",
    "edf",
    "engie",
    "veolia",
    "mutuelle",
    "assurance",
    "loyer",
    "credit",
    "emprunt",
    "impots",
    "dgfip",
];

/// Whether a word of the normalized text starts with one of the keywords. One of three letters or
/// less must be a whole word: "bar" is no "barbier", and neither is in "cabaret".
fn contains_any(haystack: &str, keywords: &[&str]) -> bool {
    let padded = format!(" {haystack} ");
    keywords.iter().any(|kw| {
        if kw.len() <= 3 {
            padded.contains(&format!(" {kw} "))
        } else {
            padded.contains(&format!(" {kw}"))
        }
    })
}

fn buckets_for_text(normalized: &str) -> Vec<DomainBucket> {
    let mut out = Vec::new();
    if contains_any(normalized, GROCERIES_KW) {
        out.push(DomainBucket::Groceries);
    }
    if contains_any(normalized, RESTAURANTS_KW) {
        out.push(DomainBucket::Restaurants);
    }
    if contains_any(normalized, HOUSING_KW) {
        out.push(DomainBucket::Housing);
    }
    if contains_any(normalized, TRANSPORT_KW) {
        out.push(DomainBucket::Transport);
    }
    if contains_any(normalized, HEALTH_KW) {
        out.push(DomainBucket::Health);
    }
    if contains_any(normalized, LEISURE_KW) {
        out.push(DomainBucket::Leisure);
    }
    out
}

fn bucket_for_category_slug(slug: &str) -> Option<DomainBucket> {
    let s = slug.to_ascii_lowercase();
    if s.starts_with("courses") || s.contains("alimentation") {
        Some(DomainBucket::Groceries)
    } else if s.starts_with("restaurants") || s.contains("restaurant") || s.contains("sortie") {
        Some(DomainBucket::Restaurants)
    } else if s.starts_with("logement") || s.contains("maison") || s.contains("brico") {
        Some(DomainBucket::Housing)
    } else if s.starts_with("transport") || s.contains("voiture") || s.contains("carburant") {
        Some(DomainBucket::Transport)
    } else if s.starts_with("sante") {
        Some(DomainBucket::Health)
    } else if s.starts_with("loisirs") || s.contains("voyage") {
        Some(DomainBucket::Leisure)
    } else {
        None
    }
}

fn is_bill(cand: &BankCandidate, cand_text_norm: &str) -> bool {
    if let Some(slug) = cand.category_slug.as_deref() {
        let s = slug.to_ascii_lowercase();
        if s.starts_with("abonnements")
            || s.starts_with("credit")
            || s.contains("abonnement")
            || s.contains("credit")
            || s.contains("emprunt")
            || s.starts_with("impots")
            || s.starts_with("factures")
        {
            return true;
        }
    }
    let raw_lower = format!(
        "{} {} {}",
        cand.description.to_lowercase(),
        cand.merchant_label
            .as_deref()
            .unwrap_or_default()
            .to_lowercase(),
        cand.counterparty
            .as_deref()
            .unwrap_or_default()
            .to_lowercase()
    );
    FORBIDDEN_MERCHANT_KW
        .iter()
        .any(|kw| raw_lower.contains(kw) || cand_text_norm.contains(kw))
}

fn candidate_text(cand: &BankCandidate) -> String {
    let mut parts = vec![cand.description.as_str()];
    if let Some(m) = cand.merchant_label.as_deref() {
        parts.push(m);
    }
    if let Some(c) = cand.counterparty.as_deref() {
        parts.push(c);
    }
    parts.join(" ")
}

fn shares_common_token(entry_tokens: &HashSet<String>, cand_tokens: &HashSet<String>) -> bool {
    entry_tokens.iter().any(|t| cand_tokens.contains(t))
}

fn has_compatible_bucket(
    entry_buckets: &[DomainBucket],
    cand: &BankCandidate,
    cand_norm: &str,
) -> bool {
    if entry_buckets.is_empty() {
        return false;
    }
    if let Some(slug) = cand.category_slug.as_deref()
        && let Some(cat_bucket) = bucket_for_category_slug(slug)
        && entry_buckets.contains(&cat_bucket)
    {
        return true;
    }
    let cand_buckets = buckets_for_text(cand_norm);
    entry_buckets.iter().any(|b| cand_buckets.contains(b))
}

fn brands_in(normalized: &str) -> Vec<&'static str> {
    BRANDS
        .iter()
        .filter(|spellings| contains_any(normalized, spellings))
        .map(|spellings| spellings[0])
        .collect()
}

/// Food shops sell meals, household goods and medicine; other kinds of shop do not mix.
fn mixes(a: DomainBucket, b: DomainBucket) -> bool {
    use DomainBucket::{Groceries, Health, Housing, Restaurants};
    a == b
        || matches!(
            (a, b),
            (Groceries, Restaurants | Housing | Health)
                | (Restaurants | Housing | Health, Groceries)
        )
}

/// Whether the transaction says it is another purchase than the entry: the entry names a shop it
/// does not carry, or both have a kind of shop and none of them mix. The voucher part of a Deliveroo
/// order carries the name of the restaurant: there the card part has to say Deliveroo.
fn contradicts(entry_norm: &str, cand: &BankCandidate, voucher_part: bool) -> bool {
    let text = normalize_text(&candidate_text(cand));
    let named = brands_in(entry_norm);
    let other_shop = !named.is_empty()
        && !(voucher_part && named.contains(&"deliveroo"))
        && !brands_in(&text).iter().any(|b| named.contains(b));
    let wanted = buckets_for_text(entry_norm);
    let mut shown = buckets_for_text(&text);
    shown.extend(
        cand.category_slug
            .as_deref()
            .and_then(bucket_for_category_slug),
    );
    if contains_any(&text, ELSEWHERE_KW) {
        shown.push(DomainBucket::Leisure);
    }
    let other_kind = !wanted.is_empty()
        && !shown.is_empty()
        && !wanted.iter().any(|w| shown.iter().any(|s| mixes(*w, *s)));
    other_shop || other_kind
}

/// Runs passes 1 to 3 for a single self-paid Tricount entry against the eligible
/// unlinked bank candidates.
pub fn match_entry(
    entry_date: NaiveDate,
    entry_description: &str,
    total_eur: Decimal,
    candidates: &[BankCandidate],
) -> MatchOutcome {
    if total_eur <= Decimal::ZERO || candidates.is_empty() {
        return MatchOutcome::NeedsReview;
    }

    let entry_norm = normalize_text(entry_description);
    let entry_tokens = significant_tokens(entry_description);
    let entry_buckets = buckets_for_text(&entry_norm);

    // ── Pass 1: exact amount (±0.05 EUR within ±5d, or ±0.01 EUR within ±10d) ─
    let tolerance = Decimal::new(5, 2); // 0.05
    let cent_tolerance = Decimal::new(1, 2); // 0.01
    let same_cent = Decimal::new(5, 3); // 0.005
    let entry_brands = brands_in(&entry_norm);
    let mut agreeing: Vec<(i64, i32)> = Vec::new();
    let mut silent: Vec<(i64, i32)> = Vec::new();
    for cand in candidates {
        let amt_diff = (cand.abs_amount_eur - total_eur).abs();
        if amt_diff > tolerance {
            continue;
        }
        let day_diff = effective_day_diff(cand, entry_date);
        let max_days = if amt_diff <= cent_tolerance { 10 } else { 5 };
        if day_diff > max_days {
            continue;
        }
        let cand_raw = candidate_text(cand);
        let cand_norm = normalize_text(&cand_raw);
        if is_bill(cand, &cand_norm) || contradicts(&entry_norm, cand, false) {
            continue;
        }
        let cents_diff = (amt_diff * Decimal::ONE_HUNDRED)
            .trunc()
            .to_string()
            .parse::<i32>()
            .unwrap_or(5);
        let score = 100 - (day_diff as i32) * 5 - cents_diff;
        if shares_common_token(&entry_tokens, &significant_tokens(&cand_raw))
            || has_compatible_bucket(&entry_buckets, cand, &cand_norm)
            || brands_in(&cand_norm)
                .iter()
                .any(|b| entry_brands.contains(b))
        {
            agreeing.push((cand.tx_id, score + 10));
        } else if amt_diff < same_cent && day_diff <= 4 {
            silent.push((cand.tx_id, score));
        }
    }
    agreeing.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    // Two purchases of the same amount on the same day are worth the same: take the first one.
    // Without a word in common, only the amount speaks: it has to point at one transaction.
    let exact = match (agreeing.first(), silent.as_slice()) {
        (Some(best), _) | (None, [best]) => Some(*best),
        (None, []) => None,
        (None, _) => return MatchOutcome::NeedsReview,
    };
    if let Some((tx_id, score)) = exact {
        return MatchOutcome::MatchedExact { tx_id, score };
    }

    // ── Pass 2: safe rounded / partial ticket within ±3 days ──────────────────
    let min_bank = (total_eur - Decimal::from(2)).max(Decimal::ZERO);
    let max_bank = (total_eur * Decimal::new(25, 1)).max(total_eur + Decimal::from(45));

    let mut pass2: Vec<(i64, i32)> = Vec::new();
    for cand in candidates {
        let day_diff = effective_day_diff(cand, entry_date);
        if day_diff > 3 {
            continue;
        }
        if cand.abs_amount_eur < min_bank || cand.abs_amount_eur > max_bank {
            continue;
        }
        let cand_raw = candidate_text(cand);
        let cand_norm = normalize_text(&cand_raw);

        // Strict guardrail: never auto-match subscriptions, credits, utilities, or taxes.
        if is_bill(cand, &cand_norm) || contradicts(&entry_norm, cand, false) {
            continue;
        }

        let cand_tokens = significant_tokens(&cand_raw);
        let token_match = shares_common_token(&entry_tokens, &cand_tokens);
        let bucket_match = has_compatible_bucket(&entry_buckets, cand, &cand_norm);
        if !token_match && !bucket_match {
            continue;
        }
        let amt_diff = (cand.abs_amount_eur - total_eur).abs();
        // A cafe and a restaurant far apart in price are two purchases, not one.
        if !token_match
            && amt_diff > Decimal::from(10)
            && !entry_buckets.contains(&DomainBucket::Groceries)
        {
            continue;
        }

        let mut score = 50;
        score += match day_diff {
            0 => 20,
            1 => 15,
            2 => 10,
            _ => 5,
        };
        if token_match {
            score += 25;
        }
        if bucket_match {
            score += 15;
        }
        if amt_diff <= Decimal::from(2) {
            score += 15;
        } else if amt_diff <= Decimal::from(10) {
            score += 8;
        } else if cand.abs_amount_eur >= total_eur {
            score += 3;
        }

        pass2.push((cand.tx_id, score));
    }

    pass2.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    if let Some(&(best_id, best_score)) = pass2.first() {
        let unambiguous = pass2
            .get(1)
            .is_none_or(|&(_, second_score)| best_score - second_score >= 10);
        if best_score >= 70 && unambiguous {
            return MatchOutcome::MatchedFuzzy {
                tx_id: best_id,
                score: best_score,
            };
        }
    }

    // ── Pass 3: needs manual review ───────────────────────────────────────────
    MatchOutcome::NeedsReview
}

/// Words of a bank label that announce a transfer, a direct debit or a cash withdrawal, never a
/// card purchase.
const NOT_A_PURCHASE: &[&str] = &["vir", "virement", "prlv", "prelevement", "retrait", "dab"];

/// Whether the sync may take this transaction for a shared expense without asking the member.
pub fn is_purchase(cand: &BankCandidate) -> bool {
    !cand.is_transfer
        && !normalize_text(&candidate_text(cand))
            .split_whitespace()
            .any(|word| NOT_A_PURCHASE.contains(&word))
}

const SAME_MERCHANT: i32 = 15;

/// What a text or a transaction says about the purchase, to tell whether two of them agree.
struct Evidence {
    tokens: HashSet<String>,
    buckets: Vec<DomainBucket>,
}

impl Evidence {
    fn of_entry(description: &str) -> Self {
        let norm = normalize_text(description);
        let mut tokens = significant_tokens(description);
        tokens.extend(brands_in(&norm).into_iter().map(str::to_owned));
        Self {
            tokens,
            buckets: buckets_for_text(&norm),
        }
    }

    /// None when the transaction is no purchase that can be shared (subscription, utility, rent,
    /// tax, transfer, direct debit).
    fn of_purchase(cand: &BankCandidate) -> Option<Self> {
        let raw = candidate_text(cand);
        let norm = normalize_text(&raw);
        if is_bill(cand, &norm) || !is_purchase(cand) {
            return None;
        }
        let mut buckets = buckets_for_text(&norm);
        buckets.extend(
            cand.category_slug
                .as_deref()
                .and_then(bucket_for_category_slug),
        );
        let mut tokens = significant_tokens(&raw);
        tokens.extend(brands_in(&norm).into_iter().map(str::to_owned));
        Some(Self { tokens, buckets })
    }

    /// [`SAME_MERCHANT`] for the same merchant word, 5 for the same kind of shop, 0 when nothing agrees.
    fn agreement(&self, other: &Self) -> i32 {
        if shares_common_token(&self.tokens, &other.tokens) {
            SAME_MERCHANT
        } else if self.buckets.iter().any(|b| other.buckets.contains(b)) {
            5
        } else {
            0
        }
    }
}

/// Pass 4: the two transactions that together paid a self-paid entry.
///
/// - A voucher and a bank card, above the daily voucher cap: the voucher within the cap and ±2 days,
///   the bank part within ±4 days, their sum within 1.50 EUR of the total. Among the entry and the
///   two labels, at least two of the three pairs must agree on the merchant or the kind of shop.
///   The entry itself must agree with one leg by the merchant, or with both by the kind of shop;
///   more than 0.05 EUR apart, only the merchant will do.
/// - Two bank debits within ±4 days: they add up to the total to 0.05 EUR, and both name the merchant
///   of the entry.
///
/// None when the best pair does not stand out.
pub fn match_split_payment(
    entry_date: NaiveDate,
    entry_description: &str,
    total_eur: Decimal,
    candidates: &[BankCandidate],
) -> Option<SplitMatch> {
    let voucher_cap = Decimal::new(2505, 2); // 25.05
    let tolerance = Decimal::new(150, 2); // 1.50
    let cent_tolerance = Decimal::new(5, 2); // 0.05

    struct Leg<'a> {
        cand: &'a BankCandidate,
        days: i32,
        says: Evidence,
    }
    let entry_norm = normalize_text(entry_description);
    let legs = |leg: SplitLeg, max_days: i64| -> Vec<Leg<'_>> {
        candidates
            .iter()
            .filter(|c| c.split_leg == Some(leg) && c.abs_amount_eur > Decimal::ZERO)
            .filter(|c| !contradicts(&entry_norm, c, leg == SplitLeg::Voucher))
            .filter_map(|cand| {
                let days = effective_day_diff(cand, entry_date);
                if days > max_days {
                    return None;
                }
                Some(Leg {
                    cand,
                    days: days as i32,
                    says: Evidence::of_purchase(cand)?,
                })
            })
            .collect()
    };
    let vouchers = legs(SplitLeg::Voucher, 2);
    let banks = legs(SplitLeg::Bank, 4);
    let entry = Evidence::of_entry(entry_description);
    let gap_of =
        |a: &Leg, b: &Leg| (a.cand.abs_amount_eur + b.cand.abs_amount_eur - total_eur).abs();
    let agreements_of = |a: &Leg, b: &Leg| {
        [
            entry.agreement(&a.says),
            entry.agreement(&b.says),
            a.says.agreement(&b.says),
        ]
    };

    let mut pairs: Vec<SplitMatch> = Vec::new();
    for voucher in &vouchers {
        if total_eur <= Decimal::from(25) || voucher.cand.abs_amount_eur > voucher_cap {
            continue;
        }
        for bank in &banks {
            let gap = gap_of(voucher, bank);
            let agreements = agreements_of(voucher, bank);
            let [to_voucher, to_bank, _] = agreements;
            let named = to_voucher == SAME_MERCHANT || to_bank == SAME_MERCHANT;
            if gap > tolerance
                || agreements.iter().filter(|a| **a > 0).count() < 2
                || !(named || (to_voucher > 0 && to_bank > 0 && gap <= cent_tolerance))
            {
                continue;
            }
            let mut score = 60 + agreements.iter().sum::<i32>();
            if gap <= cent_tolerance {
                score += 20;
            }
            // A day apart on the voucher side is enough to tell two vouchers of the cap amount.
            score -= voucher.days * 10 + bank.days * 5;
            pairs.push(SplitMatch {
                tx_ids: [voucher.cand.tx_id, bank.cand.tx_id],
                score,
            });
        }
    }
    for (i, first) in banks.iter().enumerate() {
        for second in &banks[i + 1..] {
            let agreements = agreements_of(first, second);
            if gap_of(first, second) > cent_tolerance
                || agreements.iter().any(|a| *a != SAME_MERCHANT)
            {
                continue;
            }
            pairs.push(SplitMatch {
                tx_ids: [first.cand.tx_id, second.cand.tx_id],
                score: 80 + agreements.iter().sum::<i32>() - (first.days + second.days) * 5,
            });
        }
    }
    pairs.sort_by_key(|p| std::cmp::Reverse(p.score));
    let best = pairs.first()?;
    let stands_out = pairs
        .get(1)
        .is_none_or(|second| best.score - second.score >= 10);
    stands_out.then(|| best.clone())
}

/// A Swile card purchase the voucher account only paid in part: the voucher line within 2 days and
/// a complement within 4 that add up to the entry to the cent. None unless exactly one pair does.
pub fn match_swile_complement(
    entry_date: NaiveDate,
    entry_description: &str,
    total_eur: Decimal,
    candidates: &[BankCandidate],
) -> Option<SplitMatch> {
    let within = |c: &BankCandidate, days: i64| effective_day_diff(c, entry_date) <= days;
    let cent = Decimal::new(1, 2);
    let entry_norm = normalize_text(entry_description);
    let mut found = None;
    for voucher in candidates
        .iter()
        .filter(|c| c.split_leg == Some(SplitLeg::Voucher) && within(c, 2))
        .filter(|c| !contradicts(&entry_norm, c, true))
    {
        for complement in candidates
            .iter()
            .filter(|c| c.complement.is_some() && within(c, 4))
        {
            if (voucher.abs_amount_eur + complement.abs_amount_eur - total_eur).abs() < cent {
                if found.is_some() {
                    return None;
                }
                found = Some(SplitMatch {
                    tx_ids: [voucher.tx_id, complement.tx_id],
                    score: 80,
                });
            }
        }
    }
    found
}

/// Scores and returns up to `limit` nearby bank candidates (±5 days) for the 1-click review panel.
pub fn rank_review_candidates(
    entry_date: NaiveDate,
    entry_description: &str,
    total_eur: Decimal,
    candidates: &[BankCandidate],
    limit: usize,
) -> Vec<ScoredCandidate> {
    let entry_norm = normalize_text(entry_description);
    let entry_tokens = significant_tokens(entry_description);
    let entry_buckets = buckets_for_text(&entry_norm);

    let mut scored: Vec<ScoredCandidate> = candidates
        .iter()
        .filter_map(|cand| {
            let amt_diff = (cand.abs_amount_eur - total_eur).abs();
            let day_diff = effective_day_diff(cand, entry_date);
            let max_days = if amt_diff <= Decimal::new(1, 2) {
                10
            } else {
                5
            };
            if day_diff > max_days {
                return None;
            }
            let cand_raw = candidate_text(cand);
            let cand_norm = normalize_text(&cand_raw);
            let cand_tokens = significant_tokens(&cand_raw);

            let mut score = 40 - (day_diff as i32) * 4;
            if amt_diff <= Decimal::new(5, 2) {
                score += 40;
            } else if amt_diff <= Decimal::from(2) {
                score += 25;
            } else if amt_diff <= Decimal::from(10) {
                score += 15;
            } else if cand.abs_amount_eur >= total_eur
                && cand.abs_amount_eur <= total_eur * Decimal::from(3)
            {
                score += 5;
            }
            if shares_common_token(&entry_tokens, &cand_tokens) {
                score += 20;
            }
            if has_compatible_bucket(&entry_buckets, cand, &cand_norm) {
                score += 15;
            }
            if is_bill(cand, &cand_norm) {
                score -= 25;
            }
            Some(ScoredCandidate {
                tx_id: cand.tx_id,
                score,
            })
        })
        .collect();

    scored.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.tx_id.cmp(&b.tx_id)));
    scored.truncate(limit);
    scored
}

/// Matches a Tricount `SETTLEMENT` (`BALANCE`) entry against free member bank transactions within
/// `±5 days` and `±0.05 EUR` in the expected direction:
/// - `Incoming` (`payer_name != self_alias`): expects `signed_amount_eur > 0`
/// - `Outgoing` (`payer_name == self_alias`): expects `signed_amount_eur < 0`
///
/// Gives score bonuses for settlement labels (`tricount`, `rbt`, `remboursement`, `vir`, or a
/// co-payer name token). Entries `<= 0.05 EUR` are ignored so rounding dust never matches.
pub fn match_settlement(
    entry_date: NaiveDate,
    total_eur: Decimal,
    direction: SettlementDirection,
    copayer_names: &[String],
    candidates: &[SettlementCandidate],
) -> Option<ScoredCandidate> {
    let tolerance = Decimal::new(5, 2); // 0.05 EUR
    if total_eur <= tolerance || candidates.is_empty() {
        return None;
    }

    let copayer_tokens: HashSet<String> = copayer_names
        .iter()
        .flat_map(|name| {
            normalize_text(name)
                .split_whitespace()
                .filter(|t| t.len() >= 3)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect();

    let mut scored: Vec<ScoredCandidate> = Vec::new();
    for cand in candidates {
        let cand_abs = match direction {
            SettlementDirection::Incoming => {
                if cand.signed_amount_eur <= Decimal::ZERO {
                    continue;
                }
                cand.signed_amount_eur
            }
            SettlementDirection::Outgoing => {
                if cand.signed_amount_eur >= Decimal::ZERO {
                    continue;
                }
                -cand.signed_amount_eur
            }
        };

        let amt_diff = (cand_abs - total_eur).abs();
        if amt_diff > tolerance {
            continue;
        }
        let day_diff = (cand.date - entry_date).num_days().abs();
        if day_diff > 5 {
            continue;
        }

        let cents_diff = (amt_diff * Decimal::ONE_HUNDRED)
            .trunc()
            .to_string()
            .parse::<i32>()
            .unwrap_or(5);
        let mut score = 100 - (day_diff as i32) * 5 - cents_diff;

        let mut parts = vec![cand.description.as_str()];
        if let Some(m) = cand.merchant_label.as_deref() {
            parts.push(m);
        }
        if let Some(c) = cand.counterparty.as_deref() {
            parts.push(c);
        }
        let norm = normalize_text(&parts.join(" "));
        let tokens: HashSet<&str> = norm.split_whitespace().collect();

        if norm.contains("tricount") {
            score += 25;
        }
        if norm.contains("remboursement") || tokens.contains("rbt") || tokens.contains("remb") {
            score += 15;
        }
        if copayer_tokens
            .iter()
            .any(|ct| tokens.contains(ct.as_str()) || norm.contains(ct.as_str()))
        {
            score += 15;
        }
        if tokens.contains("vir") || norm.contains("virement") {
            score += 10;
        }
        if !cand.budget_neutral {
            score += 2;
        }

        scored.push(ScoredCandidate {
            tx_id: cand.tx_id,
            score,
        });
    }

    scored.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.tx_id.cmp(&b.tx_id)));
    scored.into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Decimal {
        s.parse().unwrap()
    }

    fn day(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn cand(
        tx_id: i64,
        date: &str,
        amount: &str,
        description: &str,
        category_slug: Option<&str>,
    ) -> BankCandidate {
        let abs = d(amount);
        BankCandidate {
            tx_id,
            account_id: 1,
            account_name: "Personal".to_owned(),
            date: day(date),
            abs_amount_eur: abs,
            raw_amount: -abs,
            native_currency: "EUR".to_owned(),
            description: description.to_owned(),
            merchant_label: None,
            counterparty: None,
            category_slug: category_slug.map(str::to_owned),
            personal_share_manual: false,
            is_transfer: false,
            split_leg: None,
            complement: None,
        }
    }

    fn leg(
        tx_id: i64,
        leg: SplitLeg,
        date: &str,
        amount: &str,
        description: &str,
    ) -> BankCandidate {
        BankCandidate {
            split_leg: Some(leg),
            ..cand(tx_id, date, amount, description, None)
        }
    }

    fn split(description: &str, total: &str, candidates: &[BankCandidate]) -> Option<(i64, i64)> {
        match_split_payment(day("2026-01-10"), description, d(total), candidates)
            .map(|m| m.tx_ids.into())
    }

    #[test]
    fn pass4_pairs_the_voucher_of_the_day_with_the_bank_complement() {
        use SplitLeg::{Bank, Voucher};
        let candidates = [
            leg(1, Voucher, "2026-01-10", "25.00", "Deliveroo"),
            // The same amount the day before, at another restaurant.
            leg(2, Voucher, "2026-01-09", "25.00", "Sushi Shop"),
            // Posted six days later, the card date inside the label is the day of the purchase.
            leg(3, Bank, "2026-01-16", "13.96", "PAIEMENT CB 1001 DELIVEROO"),
            leg(4, Bank, "2026-01-10", "13.96", "PRLV SEPA DELIVEROO PLUS"),
            leg(5, Bank, "2026-01-10", "13.96", "VIR DELIVEROO"),
            leg(6, Bank, "2026-01-10", "13.96", "EDF DELIVEROO"),
        ];
        assert_eq!(split("Deliveroo", "38.96", &candidates), Some((1, 3)));
        // Rounded on Tricount, within 1.50.
        assert_eq!(split("Deliveroo", "40.00", &candidates), Some((1, 3)));
        assert_eq!(split("Deliveroo", "40.50", &candidates), None);
        // Two vouchers no score tells apart.
        let mut twins = candidates.to_vec();
        twins.push(leg(7, Voucher, "2026-01-10", "25.00", "Deliveroo"));
        assert_eq!(split("Deliveroo", "38.96", &twins), None);
    }

    #[test]
    fn pass4_needs_labels_that_agree_and_stays_within_its_windows() {
        use SplitLeg::{Bank, Voucher};
        let voucher = leg(1, Voucher, "2026-01-10", "25.00", "AUCHAN");
        let pair = |bank: BankCandidate| [voucher.clone(), bank];
        let bank = |date: &str, label: &str| leg(2, Bank, date, "84.82", label);
        let total = "109.82";
        assert_eq!(
            split("Auchan", total, &pair(bank("2026-01-14", "CB AUCHAN"))),
            Some((1, 2))
        );
        // Out of the window, or a label that agrees with nothing.
        assert_eq!(
            split("Auchan", total, &pair(bank("2026-01-15", "CB AUCHAN"))),
            None
        );
        assert_eq!(
            split("Auchan", total, &pair(bank("2026-01-10", "CB ZORGLUB"))),
            None
        );
        // Both legs agree with each other, but not with the entry.
        assert_eq!(
            split("Cadeau", total, &pair(bank("2026-01-10", "CB AUCHAN"))),
            None
        );
        // A voucher above the daily cap, and one three days away.
        for voucher in [
            leg(1, Voucher, "2026-01-10", "25.06", "AUCHAN"),
            leg(1, Voucher, "2026-01-07", "25.00", "AUCHAN"),
        ] {
            let candidates = [voucher, bank("2026-01-10", "CB AUCHAN")];
            assert_eq!(split("Auchan", total, &candidates), None);
        }
        // At or under the cap, a voucher pays alone.
        let small = [
            leg(1, Voucher, "2026-01-10", "15.00", "AUCHAN"),
            leg(2, Bank, "2026-01-10", "10.00", "CB AUCHAN"),
        ];
        assert_eq!(split("Auchan", "25.00", &small), None);
    }

    #[test]
    fn pass4_adds_up_two_debits_of_the_merchant_the_entry_names() {
        use SplitLeg::Bank;
        let debits = [
            leg(1, Bank, "2026-01-10", "12.40", "CB AMAZON MARKETPLACE"),
            leg(2, Bank, "2026-01-12", "7.60", "CB AMAZON EU"),
        ];
        assert_eq!(split("Amazon", "20.00", &debits), Some((1, 2)));
        // Close is not enough without a voucher, nor is the same kind of shop.
        assert_eq!(split("Amazon", "20.10", &debits), None);
        let shops = [
            leg(1, Bank, "2026-01-10", "12.40", "CB MONOPRIX"),
            leg(2, Bank, "2026-01-10", "7.60", "CB FRANPRIX"),
        ];
        assert_eq!(split("Courses", "20.00", &shops), None);
    }

    #[test]
    fn a_transfer_a_direct_debit_or_a_withdrawal_is_no_purchase() {
        for label in [
            "VIR EAU - THOMAS",
            "VIREMENT SEPA",
            "PRLV SEPA EAU",
            "PRÉLÈVEMENT GAZ",
            "RETRAIT DAB 0510",
            "DAB PARIS",
        ] {
            assert!(
                !is_purchase(&cand(1, "2026-01-10", "13", label, None)),
                "{label}"
            );
        }
        let mut bought = cand(1, "2026-01-10", "13", "CB VIRGIN DABBA", None);
        assert!(is_purchase(&bought));
        bought.is_transfer = true;
        assert!(!is_purchase(&bought));
    }

    #[test]
    fn the_card_date_of_the_label_replaces_the_posted_date() {
        // Posted the day before the entry, but bought seven days before it.
        for label in ["0910 CAFE ETI", "PAIEMENT CB 0910 CAFE ETI"] {
            let cafe = cand(1, "2026-10-15", "39.50", label, Some("restaurants"));
            assert_eq!(effective_day_diff(&cafe, day("2026-10-16")), 7, "{label}");
            assert_eq!(
                match_entry(day("2026-10-16"), "Resto", d("39"), &[cafe]),
                MatchOutcome::NeedsReview
            );
        }
        // Four digits that are no date shortly before the posted one belong to the shop's name.
        let shop = cand(1, "2026-10-15", "39", "1001 PIZZAS", None);
        assert_eq!(effective_day_diff(&shop, day("2026-10-15")), 0);
    }

    #[test]
    fn pass2_refuses_another_restaurant_at_another_price() {
        let cafe = |amount| cand(1, "2026-10-16", amount, "CAFE ETI", Some("restaurants"));
        let outcome = |amount| match_entry(day("2026-10-16"), "Resto", d("39"), &[cafe(amount)]);
        assert_eq!(outcome("49.50"), MatchOutcome::NeedsReview);
        assert!(matches!(
            outcome("40.00"),
            MatchOutcome::MatchedFuzzy { .. }
        ));
        // A named shop is another purchase, however close the price.
        let named = match_entry(day("2026-10-16"), "Deliveroo", d("39"), &[cafe("40.00")]);
        assert_eq!(named, MatchOutcome::NeedsReview);
    }

    #[test]
    fn every_transaction_of_a_split_gets_the_share_of_the_whole() {
        // 25.00 + 13.96 for 38.96 shared in half, then three debits of a partly shared basket.
        assert_eq!(
            compute_personal_share_percent(d("38.96"), d("19.48")),
            d("50")
        );
        assert_eq!(
            compute_personal_share_percent(d("30.10") + d("22.72") + d("20.00"), d("17.50")),
            d("75.9681")
        );
    }

    #[test]
    fn compute_personal_share_percent_matches_cent_rounding() {
        assert_eq!(
            compute_personal_share_percent(d("23.45"), d("7.50")).to_string(),
            "68.0171"
        );
        assert_eq!(
            compute_personal_share_percent(d("50.00"), d("25.00")).to_string(),
            "50"
        );
        assert_eq!(
            compute_personal_share_percent(d("20.00"), d("30.00")).to_string(),
            "0"
        );
    }

    #[test]
    fn pass1_matches_exact_amount_within_5_days() {
        let candidates = vec![
            cand(
                10,
                "2026-01-12",
                "23.45",
                "CARREFOUR MARKET",
                Some("courses"),
            ),
            cand(11, "2026-01-10", "50.00", "OTHER", Some("shopping")),
        ];
        let res = match_entry(day("2026-01-10"), "Courses", d("23.45"), &candidates);
        assert!(matches!(res, MatchOutcome::MatchedExact { tx_id: 10, .. }));
    }

    #[test]
    fn pass2_matches_partial_grocery_ticket_safely() {
        // Bank receipt is 42.30 (includes personal items), Tricount logs 24.00 for shared groceries.
        let candidates = vec![cand(
            20,
            "2026-01-11",
            "42.30",
            "CB MONOPRIX",
            Some("courses"),
        )];
        let res = match_entry(
            day("2026-01-10"),
            "Courses Monoprix",
            d("24.00"),
            &candidates,
        );
        assert!(matches!(res, MatchOutcome::MatchedFuzzy { tx_id: 20, .. }));
    }

    #[test]
    fn pass2_strictly_rejects_subscription_false_positive() {
        // Deliveroo paid via meal vouchers (not on bank) must NEVER match Canal+ subscription!
        let candidates = vec![cand(
            30,
            "2026-01-10",
            "29.99",
            "PRLV SEPA CANAL+",
            Some("abonnements"),
        )];
        let res = match_entry(
            day("2026-01-10"),
            "Deliveroo Sushi",
            d("28.50"),
            &candidates,
        );
        assert_eq!(res, MatchOutcome::NeedsReview);
    }

    #[test]
    fn pass2_rejects_ambiguous_candidates_within_10_points() {
        let candidates = vec![
            cand(40, "2026-01-10", "32.00", "CARREFOUR", Some("courses")),
            cand(41, "2026-01-10", "34.00", "MONOPRIX", Some("courses")),
        ];
        let res = match_entry(day("2026-01-10"), "Courses", d("25.00"), &candidates);
        assert_eq!(res, MatchOutcome::NeedsReview);
    }

    #[test]
    fn parses_embedded_cb_date_across_year_boundary() {
        assert_eq!(
            parse_embedded_card_date("PAIEMENT CB 3112 PARIS RESTAURANT", day("2026-01-06")),
            Some(day("2025-12-31"))
        );
        assert_eq!(
            parse_embedded_card_date("PAIEMENT CB  0212 PARIS PICNIC", day("2026-12-08")),
            Some(day("2026-12-02"))
        );
        assert_eq!(
            parse_embedded_card_date("PAIEMENT PSC 2510 BOULANGERIE", day("2026-11-02")),
            Some(day("2026-10-25"))
        );
        assert_eq!(
            parse_embedded_card_date("CARTE BNP DU 050621 PHARMACIE", day("2021-06-09")),
            Some(day("2021-06-05"))
        );
    }

    #[test]
    fn pass1_matches_year_rollover_cb_date_and_december_picnic() {
        // Posted 2026-01-06, actual purchase 2025-12-31 embedded as `PAIEMENT CB 3112`
        let c_ny = cand(
            50,
            "2026-01-06",
            "64.20",
            "PAIEMENT CB 3112 PARIS BISTRO",
            Some("restaurants"),
        );
        let res_ny = match_entry(day("2025-12-31"), "Réveillon Bistro", d("64.20"), &[c_ny]);
        assert_eq!(
            res_ny,
            MatchOutcome::MatchedExact {
                tx_id: 50,
                score: 110
            }
        );

        // Posted 2026-12-08, actual purchase 2026-12-02 embedded as `PAIEMENT CB  0212 PARIS PICNIC`
        let c_picnic = cand(
            51,
            "2026-12-08",
            "54.80",
            "PAIEMENT CB  0212 PARIS PICNIC",
            Some("courses"),
        );
        let res_picnic = match_entry(day("2026-12-02"), "Courses Picnic", d("54.80"), &[c_picnic]);
        assert_eq!(
            res_picnic,
            MatchOutcome::MatchedExact {
                tx_id: 51,
                score: 110
            }
        );
    }

    #[test]
    fn pass1_allows_up_to_10_days_for_cent_exact_debit_and_prefers_closer_date() {
        // Delayed debit at J+9 with no embedded date still matches if cent-exact (<= 0.01 EUR)
        let delayed = cand(
            60,
            "2026-03-10",
            "38.90",
            "SUMERIA ZOOPLUS",
            Some("shopping"),
        );
        let res = match_entry(
            day("2026-03-01"),
            "Croquettes Zooplus",
            d("38.90"),
            std::slice::from_ref(&delayed),
        );
        assert_eq!(
            res,
            MatchOutcome::MatchedExact {
                tx_id: 60,
                score: 65 // 100 - 9*5 + 10 (common token "zooplus")
            }
        );

        // Closer date scores higher than J+9
        let closer = cand(61, "2026-03-02", "38.90", "ZOOPLUS", Some("shopping"));
        let res_both = match_entry(
            day("2026-03-01"),
            "Croquettes Zooplus",
            d("38.90"),
            &[delayed, closer],
        );
        assert_eq!(
            res_both,
            MatchOutcome::MatchedExact {
                tx_id: 61,
                score: 105
            }
        );

        // > 10 days still rejected
        let too_late = cand(62, "2026-03-12", "38.90", "ZOOPLUS", Some("shopping"));
        let res_late = match_entry(day("2026-03-01"), "Zooplus", d("38.90"), &[too_late]);
        assert_eq!(res_late, MatchOutcome::NeedsReview);
    }

    fn settlement_cand(
        tx_id: i64,
        date: &str,
        signed_amount: &str,
        description: &str,
    ) -> SettlementCandidate {
        SettlementCandidate {
            tx_id,
            date: day(date),
            signed_amount_eur: d(signed_amount),
            description: description.to_owned(),
            merchant_label: None,
            counterparty: None,
            budget_neutral: false,
        }
    }

    #[test]
    fn a_keyword_is_never_found_inside_another_word() {
        for text in [
            "frais de transaction",
            "debut de mois",
            "barbier",
            "cabaret",
        ] {
            assert!(buckets_for_text(&normalize_text(text)).is_empty(), "{text}");
        }
        assert_eq!(
            buckets_for_text(&normalize_text("Transports en commun")),
            [DomainBucket::Transport]
        );
        assert_eq!(
            buckets_for_text(&normalize_text("Restaurants & bar")),
            [DomainBucket::Restaurants]
        );
    }

    #[test]
    fn match_settlement_respects_direction_and_prefers_transfer_keywords() {
        let cands = vec![
            // Wrong sign (outgoing) for an incoming settlement
            settlement_cand(1, "2026-12-04", "-344.28", "VIR SEPA ROBIN TRICOUNT"),
            // Generic incoming credit
            settlement_cand(2, "2026-12-04", "344.28", "CREDIT DIVERS"),
            // Real incoming settlement from Robin with Tricount keyword
            settlement_cand(3, "2026-12-05", "344.28", "VIR SEPA ROBIN RBT TRICOUNT"),
        ];
        let matched = match_settlement(
            day("2026-12-04"),
            d("344.28"),
            SettlementDirection::Incoming,
            &["Robin".to_owned()],
            &cands,
        )
        .expect("should match incoming wire");
        assert_eq!(matched.tx_id, 3);
        assert!(matched.score > 140);

        // Outgoing settlement (Alice -> Robin) matches tx 1 and ignores positive credits
        let outgoing = match_settlement(
            day("2026-12-04"),
            d("344.28"),
            SettlementDirection::Outgoing,
            &["Robin".to_owned()],
            &cands,
        )
        .expect("should match outgoing wire");
        assert_eq!(outgoing.tx_id, 1);
    }

    #[test]
    fn match_settlement_rejects_tiny_amounts_out_of_window_and_amount_drift() {
        let tiny = vec![settlement_cand(10, "2026-12-04", "0.04", "VIR TRICOUNT")];
        assert!(
            match_settlement(
                day("2026-12-04"),
                d("0.04"),
                SettlementDirection::Incoming,
                &["Robin".to_owned()],
                &tiny,
            )
            .is_none()
        );

        let too_far = vec![settlement_cand(
            11,
            "2026-12-10",
            "120.00",
            "VIR ROBIN TRICOUNT",
        )];
        assert!(
            match_settlement(
                day("2026-12-04"),
                d("120.00"),
                SettlementDirection::Incoming,
                &["Robin".to_owned()],
                &too_far,
            )
            .is_none()
        );

        let wrong_amt = vec![settlement_cand(
            12,
            "2026-12-04",
            "120.08",
            "VIR ROBIN TRICOUNT",
        )];
        assert!(
            match_settlement(
                day("2026-12-04"),
                d("120.00"),
                SettlementDirection::Incoming,
                &["Robin".to_owned()],
                &wrong_amt,
            )
            .is_none()
        );
    }

    fn exact(entry: &str, candidates: &[BankCandidate]) -> Option<i64> {
        match match_entry(day("2026-01-10"), entry, d("30.00"), candidates) {
            MatchOutcome::MatchedExact { tx_id, .. } => Some(tx_id),
            _ => None,
        }
    }

    #[test]
    fn a_contradiction_is_never_linked_on_the_amount() {
        for (entry, label) in [
            ("Deliveroo", "CB STEAM GAMES"),
            ("Amazon", "CB APPLE COM BILL"),
            ("Amazon", "CB RESTAURANT DU PORT"),
            ("Courses", "CB TEMPLE BOXE CLUB"),
            ("Courses", "CB DISNEY PLUS"),
            ("Courses", "CB NETFLIX"),
            ("Courses", "CB INTERFLORA"),
            ("Taxi", "CB RESTAURANT DU PORT"),
            ("Courses Auchan", "CB CARREFOUR"),
        ] {
            let other = cand(1, "2026-01-10", "30.00", label, None);
            assert_eq!(exact(entry, &[other]), None, "{entry} / {label}");
        }
        // The same shop, however the label spells it, and the kinds of shop that mix.
        for (entry, label) in [
            ("Deliveroo", "CB DELIVEROO"),
            ("Amazon", "CB AMZN MKTP"),
            ("Amazon cadeau", "CB AMAZON EU"),
            ("Courses", "CB FRANPRIX"),
            ("Taxi", "CB G7 TAXI"),
            ("Courses Auchan", "CB AUCHAN"),
            ("Dejeuner", "CB BOULANGERIE DUPONT"),
        ] {
            let same = cand(1, "2026-01-10", "30.00", label, None);
            assert_eq!(exact(entry, &[same]), Some(1), "{entry} / {label}");
        }
    }

    #[test]
    fn a_label_that_says_nothing_needs_the_exact_cent_and_no_rival() {
        for (entry, label) in [
            ("Chat", "CB CROQUETTES DIRECT"),
            ("Litiere", "CB ANIMALERIE EN LIGNE"),
            ("Lave vaisselle", "CB SOS REPARATEUR"),
            ("Canape", "CB GRAND MEUBLE"),
            ("Sac chat", "CB AMAZON EU"),
            ("Verre", "CB LE COMPTOIR"),
            ("Vie claire", "CB VINTED"),
            ("Shampoing", "CB MEUBLES MARTIN"),
            ("Rideau", "CB CAGNOTTE"),
        ] {
            let paid = |date, amount| cand(1, date, amount, label, None);
            let cent_exact = paid("2026-01-14", "30.00");
            assert_eq!(exact(entry, &[cent_exact]), Some(1), "{entry} / {label}");
            for (date, amount) in [("2026-01-10", "30.01"), ("2026-01-15", "30.00")] {
                assert_eq!(
                    exact(entry, &[paid(date, amount)]),
                    None,
                    "{entry} / {label}"
                );
            }
            let rival = cand(2, "2026-01-10", "30.00", "CB ZORGLUB", None);
            assert_eq!(exact(entry, &[paid("2026-01-10", "30.00"), rival]), None);
        }
        let subscription = cand(1, "2026-01-10", "30.00", "CB NETFLIX", None);
        assert_eq!(exact("Chat", &[subscription]), None);
    }

    #[test]
    fn pass4_needs_the_entry_to_agree_with_the_pair() {
        use SplitLeg::{Bank, Voucher};
        let pair = |first: &str, second: &str| {
            [
                leg(1, Voucher, "2026-01-10", "25.00", first),
                leg(2, Bank, "2026-01-12", "13.96", second),
            ]
        };
        // A voucher and an unrelated bar, two days later, whose sum is close.
        let stray = pair("SUSHI SHOP", "CB LE COMPTOIR BAR");
        assert_eq!(split("Deliveroo", "38.96", &stray), None);
        assert_eq!(split("Deliveroo", "40.00", &stray), None);
        // The voucher of a Deliveroo order names the restaurant, the card names Deliveroo.
        let order = pair("SUSHI SHOP", "CB DELIVEROO");
        assert_eq!(split("Deliveroo", "38.96", &order), Some((1, 2)));
        assert_eq!(split("Deliveroo", "40.00", &order), Some((1, 2)));
        // The kind of shop with both legs is enough to the cent only.
        let meal = pair("SUSHI SHOP", "CB LE COMPTOIR BAR");
        assert_eq!(split("Resto", "38.96", &meal), Some((1, 2)));
        assert_eq!(split("Resto", "40.00", &meal), None);
    }

    #[test]
    fn a_complement_is_refused_to_an_entry_the_voucher_contradicts() {
        let voucher = leg(1, SplitLeg::Voucher, "2026-01-10", "25.00", "CARREFOUR");
        let complement = BankCandidate {
            complement: Some(Complement {
                charge_id: 2,
                refund_id: 3,
                charge: d("50"),
                refund: d("43"),
            }),
            ..leg(
                2,
                SplitLeg::Bank,
                "2026-01-10",
                "7.00",
                "Transaction carte : Swile",
            )
        };
        let pair = [voucher, complement];
        let linked = |entry| match_swile_complement(day("2026-01-10"), entry, d("32.00"), &pair);
        assert!(linked("Courses").is_some());
        assert!(linked("Auchan").is_none());
        assert!(linked("Taxi").is_none());
    }
}
