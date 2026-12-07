// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Blacklists: copied into `blacklist_entries`, then used as hostile list entries with their
//! own source, so every check flags them (lists.rs).
//!
//! Sources:
//! - **Alliance blacklist:** a public Google Sheet (URL in Reporter's settings), fetched once a
//!   day. It has names only; they're resolved to EVE IDs with public ESI and cached. Its
//!   Discord and QQ columns are personal contact details and are never read. A failed or
//!   odd-looking fetch keeps the previous copy and says why, rather than emptying the list.
//! - **Sovrel blacklist:** entries added in Sovrel. Blacklisting an account adds one entry per
//!   character (with its owner hash), signs the account out for good, drops it to the default
//!   State, removes its groups (and so its Discord roles), and keeps its characters from signing
//!   in on any account. A character sold to someone else gets a new owner hash and is released.

use super::{Config, RESTRICTED_PERMISSION, ULTRA_PERMISSION};
use crate::{AppState, admin::Tx, session::CurrentAccount};
use chrono::{Duration, Utc};
use esi_engine::client::{DEFAULT_COMPATIBILITY_DATE, ESI_BASE_URL};
use regex::Regex;
use serde::Serialize;
use sqlx::PgPool;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::LazyLock,
};
use uuid::Uuid;

pub const ALLIANCE: &str = "alliance";
pub const SOVREL: &str = "sovrel";
const ALLIANCE_LABEL: &str = "alliance blacklist";
const SOVREL_LABEL: &str = "Sovrel blacklist";
const BOTH_LABEL: &str = "Sovrel and alliance blacklists";

const ESI_BATCH: usize = 500;
const MAX_CSV_BYTES: usize = 5_000_000;
const RETRY_UNRESOLVED_DAYS: i64 = 7;

pub fn label(source: &str) -> &'static str {
    if source == ALLIANCE {
        ALLIANCE_LABEL
    } else {
        SOVREL_LABEL
    }
}

/// Whether a list hit's source is a blacklist (report wording and "@blacklist" go by this).
pub fn is_blacklist_source(source: &str) -> bool {
    matches!(source, ALLIANCE_LABEL | SOVREL_LABEL | BOTH_LABEL)
}

/// EVE ID → list source label for every resolved entry.
pub async fn blacklisted(db: &PgPool) -> Result<HashMap<i64, String>, sqlx::Error> {
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT DISTINCT entity_id, source FROM blacklist_entries WHERE entity_id IS NOT NULL",
    )
    .fetch_all(db)
    .await?;
    let mut found: HashMap<i64, BTreeSet<String>> = HashMap::new();
    for (id, source) in rows {
        found.entry(id).or_default().insert(source);
    }
    Ok(found
        .into_iter()
        .map(|(id, sources)| {
            let label = if sources.len() > 1 {
                BOTH_LABEL
            } else {
                label(sources.iter().next().map(String::as_str).unwrap_or(SOVREL))
            };
            (id, label.to_string())
        })
        .collect())
}

/// The highest restriction level whose reasons this viewer may read.
pub fn viewer_restriction(viewer: &CurrentAccount) -> i16 {
    if viewer.has_permission(ULTRA_PERMISSION) {
        2
    } else if viewer.has_permission(RESTRICTED_PERMISSION) {
        1
    } else {
        0
    }
}

#[derive(Serialize, sqlx::FromRow, Clone, Debug)]
pub struct Entry {
    pub id: i64,
    pub source: String,
    pub entity_id: Option<i64>,
    pub entity_type: String,
    pub name: String,
    pub main_name: String,
    pub reason: String,
    pub added_by: String,
    pub added_on: String,
    pub verification: String,
    pub restriction: i16,
    pub account_id: Option<Uuid>,
}

pub const ENTRY_COLS: &str =
    "id, source, entity_id, entity_type, name, main_name, reason, added_by,
     added_on, verification, restriction, account_id";

/// Hides what the viewer may not read: the reason, added-by and verification of entries above
/// their restriction level.
pub fn redact(mut e: Entry, level: i16) -> Entry {
    if e.restriction > level {
        e.reason = String::new();
        e.added_by = String::new();
        e.verification = String::new();
    }
    e
}

// ---------------------------------------------------------------------------
// Sign-in and accounts
// ---------------------------------------------------------------------------

/// Whether this character may not sign in: it is on the Sovrel blacklist (with this owner hash,
/// or blacklisted by ID alone), or it belongs to a blacklisted account.
pub async fn character_blocked(
    tx: &mut Tx<'_>,
    character_id: i64,
    owner_hash: &str,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM blacklist_entries
                        WHERE source = 'sovrel' AND entity_type = 'character' AND entity_id = $1
                          AND (owner_hash IS NULL OR owner_hash = $2))
             OR EXISTS (SELECT 1 FROM characters c JOIN accounts a ON a.id = c.account_id
                        WHERE c.character_id = $1 AND c.owner_hash = $2
                          AND a.blacklisted_at IS NOT NULL)",
    )
    .bind(character_id)
    .bind(owner_hash)
    .fetch_one(&mut **tx)
    .await
}

/// Blacklists an account: an entry per character, signed out and locked, groups removed. The
/// caller re-evaluates its State (the default State for a blacklisted account) and Discord.
pub async fn blacklist_account(
    tx: &mut Tx<'_>,
    account: Uuid,
    added_by: &str,
    actor: Uuid,
    reason: &str,
    restriction: i16,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        "UPDATE accounts SET blacklisted_at = COALESCE(blacklisted_at, NOW()), updated_at = NOW()
         WHERE id = $1",
    )
    .bind(account)
    .execute(&mut **tx)
    .await?;
    // The refresh token stops here. Status `revoked` is what every sweep checks, and wiping
    // the ciphertext means a later status flip cannot spend it. Sign-in still uses
    // `blacklisted_at`, not `is_active`.
    sqlx::query(
        "UPDATE esi_tokens SET status = 'revoked', last_error = 'account blacklisted',
                encrypted_refresh_token = decode('00', 'hex'), nonce = decode('00', 'hex'),
                updated_at = NOW()
         WHERE character_id IN (SELECT character_id FROM characters WHERE account_id = $1)",
    )
    .bind(account)
    .execute(&mut **tx)
    .await?;
    let added = sqlx::query(
        "INSERT INTO blacklist_entries (source, entity_id, entity_type, name, reason, added_by,
                                        added_on, restriction, owner_hash, account_id,
                                        added_by_account)
         SELECT 'sovrel', c.character_id, 'character', c.character_name, $2, $3,
                to_char(NOW(), 'Mon FMDD, YYYY'), $4, c.owner_hash, c.account_id, $5
         FROM characters c WHERE c.account_id = $1
         ON CONFLICT (entity_id) WHERE source = 'sovrel' DO UPDATE SET
             reason = EXCLUDED.reason, restriction = EXCLUDED.restriction,
             owner_hash = EXCLUDED.owner_hash, account_id = EXCLUDED.account_id",
    )
    .bind(account)
    .bind(reason)
    .bind(added_by)
    .bind(restriction)
    .bind(actor)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    sqlx::query("DELETE FROM sessions WHERE account_id = $1")
        .bind(account)
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM group_memberships WHERE account_id = $1")
        .bind(account)
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM group_requests WHERE account_id = $1")
        .bind(account)
        .execute(&mut **tx)
        .await?;
    Ok(added)
}

/// Lifts an account's blacklisting: its entries go, and it may sign in again.
pub async fn lift_account(tx: &mut Tx<'_>, account: Uuid) -> Result<u64, sqlx::Error> {
    sqlx::query(
        "UPDATE accounts SET blacklisted_at = NULL, is_active = TRUE, updated_at = NOW()
         WHERE id = $1",
    )
    .bind(account)
    .execute(&mut **tx)
    .await?;
    Ok(
        sqlx::query("DELETE FROM blacklist_entries WHERE source = 'sovrel' AND account_id = $1")
            .bind(account)
            .execute(&mut **tx)
            .await?
            .rows_affected(),
    )
}

// ---------------------------------------------------------------------------
// The alliance sheet
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct SheetRow {
    pub name: String,
    pub entity_type: String,
    pub main_name: String,
    pub reason: String,
    pub added_by: String,
    pub added_on: String,
    pub verification: String,
}

/// The CSV export link for any link to a Google Sheet (edit, view, with or without a tab).
/// Anything else is refused.
pub fn export_url(url: &str) -> Result<String, String> {
    let parsed = url::Url::parse(url.trim()).map_err(|_| "not a link".to_string())?;
    static PATH: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^/spreadsheets/d/([A-Za-z0-9_-]+)").unwrap());
    let id = PATH
        .captures(parsed.path())
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string());
    let (true, Some("docs.google.com"), Some(id)) =
        (parsed.scheme() == "https", parsed.host_str(), id)
    else {
        return Err("not a docs.google.com/spreadsheets link".into());
    };
    let from = |text: &str| {
        url::form_urlencoded::parse(text.as_bytes())
            .find(|(k, _)| k == "gid")
            .map(|(_, v)| v.to_string())
    };
    let gid = parsed
        .query()
        .and_then(from)
        .or_else(|| parsed.fragment().and_then(from))
        .filter(|g| !g.is_empty() && g.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or_else(|| "0".into());
    Ok(format!(
        "https://docs.google.com/spreadsheets/d/{id}/export?format=csv&gid={gid}"
    ))
}

static GROUP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^~?\s*(?P<name>.+?)\s*[(\[{]\s*(?P<kind>corp|corporation|alliance|alli)\s*[)\]}]\s*$",
    )
    .unwrap()
});
static SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[,;/\n]+").unwrap());
static NOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\(([^)]*)\)\s*$").unwrap());
static GROUP_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\s*(corp|corporation|alliance|alli)\s*$").unwrap());
static SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

/// Drops a trailing note like "(retired)" (but not "(corp)"), odd quotes, extra spaces and a
/// trailing "?".
fn clean(name: &str) -> String {
    let name = name
        .replace('\u{200b}', "")
        .replace(['\u{2019}', '\u{2018}'], "'");
    let name = match NOTE.captures(&name) {
        Some(c) if !GROUP_WORD.is_match(&c[1]) => name[..c.get(0).unwrap().start()].to_string(),
        _ => name,
    };
    SPACE
        .replace_all(&name, " ")
        .trim()
        .trim_end_matches('?')
        .trim()
        .to_string()
}

/// Names in a cell: one per line, or separated by commas, semicolons or slashes (EVE names
/// can't contain any of them).
fn names(cell: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in SPLIT.split(cell) {
        let name = clean(part);
        let len = name.chars().count();
        if (3..=50).contains(&len) && !out.iter().any(|n| n.to_lowercase() == name.to_lowercase()) {
            out.push(name);
        }
    }
    out
}

/// (name, entity type) for a Main cell: "~Some Corp (corp)", "~Some Alliance {alliance}", or a
/// character. A bare leading "~" is the sheet's mark for a corporation.
fn main_entity(text: &str) -> (String, &'static str) {
    if let Some(c) = GROUP.captures(text) {
        let kind = if c["kind"].to_lowercase().starts_with("alli") {
            "alliance"
        } else {
            "corporation"
        };
        return (clean(&c["name"]), kind);
    }
    if let Some(rest) = text.strip_prefix('~') {
        return (clean(rest), "corporation");
    }
    (text.to_string(), "character")
}

fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Rows of the alliance blacklist as entries, alts included.
pub fn parse_sheet(text: &str) -> Result<Vec<SheetRow>, String> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());
    let rows: Vec<Vec<String>> = reader
        .records()
        .filter_map(Result::ok)
        .map(|r| r.iter().map(str::to_string).collect())
        .collect();
    let header = rows
        .iter()
        .take(10)
        .position(|row| {
            row.iter()
                .any(|c| c.trim().to_lowercase().starts_with("main"))
        })
        .ok_or("no header row with a Main column")?;
    const COLUMNS: [(&str, &str); 5] = [
        ("main", "main"),
        ("date added", "added_on"),
        ("added by", "added_by"),
        ("reason", "reason"),
        ("verification", "verification"),
    ];
    let mut fields: HashMap<&str, usize> = HashMap::new();
    let mut alts: Vec<usize> = Vec::new();
    for (i, cell) in rows[header].iter().enumerate() {
        let english = cell.split('/').next().unwrap_or("").trim().to_lowercase();
        if english.starts_with("discord") || english.starts_with("qq") {
            continue; // personal contact details: never read
        }
        if english.starts_with("known alt") {
            alts.push(i);
            continue;
        }
        for (prefix, field) in COLUMNS {
            if english.starts_with(prefix) && !fields.contains_key(field) {
                fields.insert(field, i);
            }
        }
    }
    let (Some(&main_col), Some(&reason_col)) = (fields.get("main"), fields.get("reason")) else {
        return Err("the Main or Reason column is missing (the sheet's columns changed?)".into());
    };
    let cell = |row: &Vec<String>, i: Option<usize>| -> String {
        i.and_then(|i| row.get(i))
            .map(|c| c.trim().to_string())
            .unwrap_or_default()
    };

    let mut entries = Vec::new();
    for row in &rows[header + 1..] {
        let mains = names(&cell(row, Some(main_col)));
        let Some(first) = mains.first() else { continue };
        let reason = cell(row, Some(reason_col));
        let added_by = truncate(&cell(row, fields.get("added_by").copied()), 255);
        let added_on = truncate(&cell(row, fields.get("added_on").copied()), 64);
        let verification = truncate(&cell(row, fields.get("verification").copied()), 255);
        let (main_name, main_type) = main_entity(first);
        let make = |name: String, entity_type: &str, main: String| SheetRow {
            name,
            entity_type: entity_type.to_string(),
            main_name: main,
            reason: reason.clone(),
            added_by: added_by.clone(),
            added_on: added_on.clone(),
            verification: verification.clone(),
        };
        entries.push(make(main_name.clone(), main_type, String::new()));
        // A second name in the Main cell, and every alt, is listed under the main.
        let mut seen: HashSet<String> = HashSet::from([main_name.to_lowercase()]);
        let others = mains[1..]
            .iter()
            .cloned()
            .chain(alts.iter().flat_map(|&i| names(&cell(row, Some(i)))));
        for alt in others {
            if seen.insert(alt.to_lowercase()) {
                entries.push(make(alt, "character", main_name.clone()));
            }
        }
    }
    Ok(entries)
}

#[derive(serde::Deserialize, Default)]
struct IdsResponse {
    #[serde(default)]
    characters: Vec<IdHit>,
    #[serde(default)]
    corporations: Vec<IdHit>,
    #[serde(default)]
    alliances: Vec<IdHit>,
}
#[derive(serde::Deserialize)]
struct IdHit {
    id: i64,
    name: String,
}

/// ESI /universe/ids for some names. A batch ESI rejects (one bad name fails the whole call) is
/// split until the bad names are on their own.
async fn post_ids(state: &AppState, names: &[String]) -> Result<IdsResponse, String> {
    if names.is_empty() {
        return Ok(IdsResponse::default());
    }
    let res = state
        .http
        .post(format!("{ESI_BASE_URL}/universe/ids"))
        .header("X-Compatibility-Date", DEFAULT_COMPATIBILITY_DATE)
        .json(names)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    state
        .esi_limiter
        .record_headers(res.status().as_u16(), res.headers())
        .await;
    if res.status().as_u16() == 400 {
        if names.len() == 1 {
            return Ok(IdsResponse::default());
        }
        let half = names.len() / 2;
        let mut a = Box::pin(post_ids(state, &names[..half])).await?;
        let b = Box::pin(post_ids(state, &names[half..])).await?;
        a.characters.extend(b.characters);
        a.corporations.extend(b.corporations);
        a.alliances.extend(b.alliances);
        return Ok(a);
    }
    if !res.status().is_success() {
        return Err(format!("EVE's API returned {}", res.status()));
    }
    Ok(res.json().await.unwrap_or_default())
}

/// One exact name → (EVE ID, category, name as EVE spells it), for adding list and blacklist
/// entries by hand. Characters first, then corporations, then alliances.
pub async fn lookup_name(
    state: &AppState,
    name: &str,
) -> Result<Option<(i64, &'static str, String)>, String> {
    let name = name.trim();
    if name.is_empty() {
        return Ok(None);
    }
    let data = post_ids(state, &[name.to_string()]).await?;
    for (cat, hits) in [
        ("character", data.characters),
        ("corporation", data.corporations),
        ("alliance", data.alliances),
    ] {
        if let Some(h) = hits.into_iter().find(|h| h.name.eq_ignore_ascii_case(name)) {
            return Ok(Some((h.id, cat, h.name)));
        }
    }
    Ok(None)
}

/// (category, lower-case name) → EVE ID or None. Cached; a name not found is looked up again
/// after RETRY_UNRESOLVED_DAYS.
async fn resolve(
    state: &AppState,
    wanted: &BTreeSet<(String, String)>,
) -> Result<HashMap<(String, String), Option<i64>>, String> {
    let db = &state.db;
    let keys: HashMap<(String, String), String> = wanted
        .iter()
        .map(|(cat, name)| ((cat.clone(), name.to_lowercase()), name.clone()))
        .collect();
    let lower: Vec<String> = keys.keys().map(|k| k.1.clone()).collect();
    let cached: Vec<(String, String, Option<i64>, chrono::DateTime<Utc>)> = sqlx::query_as(
        "SELECT name, category, entity_id, checked_at FROM reporter_resolved_names
         WHERE name = ANY($1)",
    )
    .bind(&lower)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    let retry_before = Utc::now() - Duration::days(RETRY_UNRESOLVED_DAYS);
    let mut result: HashMap<(String, String), Option<i64>> = HashMap::new();
    for (name, cat, id, checked) in cached {
        let key = (cat, name);
        if keys.contains_key(&key) && (id.is_some() || checked >= retry_before) {
            result.insert(key, id);
        }
    }
    let todo: Vec<(String, String)> = keys
        .keys()
        .filter(|k| !result.contains_key(*k))
        .cloned()
        .collect();
    if todo.is_empty() {
        return Ok(result);
    }
    let names: Vec<String> = todo
        .iter()
        .map(|k| keys[k].clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut found: HashMap<(String, String), i64> = HashMap::new();
    for chunk in names.chunks(ESI_BATCH) {
        let data = post_ids(state, chunk).await?;
        for (cat, hits) in [
            ("character", data.characters),
            ("corporation", data.corporations),
            ("alliance", data.alliances),
        ] {
            for h in hits {
                found.insert((cat.to_string(), h.name.to_lowercase()), h.id);
            }
        }
    }
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    for key in &todo {
        let id = found.get(key).copied();
        sqlx::query(
            "INSERT INTO reporter_resolved_names (name, category, entity_id, checked_at)
             VALUES ($1, $2, $3, NOW())
             ON CONFLICT (name, category) DO UPDATE SET entity_id = EXCLUDED.entity_id,
                 checked_at = NOW()",
        )
        .bind(&key.1)
        .bind(&key.0)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
        result.insert(key.clone(), id);
    }
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(result)
}

/// Fetches, parses and resolves the alliance sheet, replacing the previous copy only when all of
/// that worked. Records how it went in the settings.
pub async fn sync_alliance_sheet(state: &AppState) -> Result<String, String> {
    let mut config: Config = super::load_config(&state.db)
        .await
        .map_err(|e| e.to_string())?;
    if config.alliance_blacklist_url.trim().is_empty() {
        return Ok("no alliance blacklist link set".into());
    }
    let previous: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM blacklist_entries WHERE source = 'alliance'")
            .fetch_one(&state.db)
            .await
            .map_err(|e| e.to_string())?;
    let now = Utc::now();
    config.alliance_blacklist_tried_at = Some(now);
    let outcome = fetch_sheet(state, &config.alliance_blacklist_url, previous).await;
    let message = match &outcome {
        Ok((entries, unresolved)) => {
            config.alliance_blacklist_fetched_at = Some(now);
            format!(
                "OK {} UTC: {entries} entries{}.",
                now.format("%Y-%m-%d %H:%M"),
                if *unresolved > 0 {
                    format!(", {unresolved} names not found in EVE")
                } else {
                    String::new()
                }
            )
        }
        Err(e) => {
            tracing::warn!(error = %e, "Alliance blacklist fetch failed");
            format!(
                "Failed {} UTC: {e}. Kept the previous {previous} entries.",
                now.format("%Y-%m-%d %H:%M")
            )
        }
    };
    // Re-read so a settings change made meanwhile isn't overwritten.
    let mut fresh = super::load_config(&state.db)
        .await
        .map_err(|e| e.to_string())?;
    fresh.alliance_blacklist_status = message.clone();
    if outcome.is_ok() {
        fresh.alliance_blacklist_fetched_at = config.alliance_blacklist_fetched_at;
    }
    super::save_config(&state.db, &fresh)
        .await
        .map_err(|e| e.to_string())?;
    outcome.map(|_| message)
}

async fn fetch_sheet(state: &AppState, url: &str, previous: i64) -> Result<(usize, usize), String> {
    let res = state
        .http
        .get(export_url(url)?)
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        return Err(format!("the sheet returned {}", res.status()));
    }
    if res
        .content_length()
        .is_some_and(|n| n > MAX_CSV_BYTES as u64)
    {
        return Err(format!(
            "the export is over {} MB",
            MAX_CSV_BYTES / 1_000_000
        ));
    }
    let bytes = read_capped(res).await?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}');
    if text.trim_start().starts_with('<') {
        return Err("got a web page, not CSV (is the sheet still public?)".into());
    }
    let rows = parse_sheet(text)?;
    if previous >= 20 && (rows.len() as i64) < previous / 2 {
        return Err(format!(
            "only {} entries, down from {previous}; not replacing the list",
            rows.len()
        ));
    }
    let wanted: BTreeSet<(String, String)> = rows
        .iter()
        .map(|r| (r.entity_type.clone(), r.name.clone()))
        .collect();
    let ids = resolve(state, &wanted).await?;
    let mut tx = state.db.begin().await.map_err(|e| e.to_string())?;
    sqlx::query("DELETE FROM blacklist_entries WHERE source = 'alliance'")
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    let mut unresolved = 0;
    for r in &rows {
        let id = ids
            .get(&(r.entity_type.clone(), r.name.to_lowercase()))
            .copied()
            .flatten();
        if id.is_none() {
            unresolved += 1;
        }
        sqlx::query(
            "INSERT INTO blacklist_entries (source, entity_id, entity_type, name, main_name, reason,
                                            added_by, added_on, verification)
             VALUES ('alliance', $1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(id)
        .bind(&r.entity_type)
        .bind(truncate(&r.name, 255))
        .bind(truncate(&r.main_name, 255))
        .bind(&r.reason)
        .bind(&r.added_by)
        .bind(&r.added_on)
        .bind(&r.verification)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    }
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok((rows.len(), unresolved))
}

/// Reads the body in chunks and stops once it passes the cap, so a huge export is not
/// buffered first and checked after.
async fn read_capped(mut res: reqwest::Response) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|e| e.to_string())? {
        if buf.len().saturating_add(chunk.len()) > MAX_CSV_BYTES {
            return Err(format!(
                "the export is over {} MB",
                MAX_CSV_BYTES / 1_000_000
            ));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_links() {
        assert_eq!(
            export_url("https://docs.google.com/spreadsheets/d/AbC_1-x/edit#gid=123").unwrap(),
            "https://docs.google.com/spreadsheets/d/AbC_1-x/export?format=csv&gid=123"
        );
        assert_eq!(
            export_url("https://docs.google.com/spreadsheets/d/AbC/edit?usp=sharing").unwrap(),
            "https://docs.google.com/spreadsheets/d/AbC/export?format=csv&gid=0"
        );
        assert!(export_url("http://docs.google.com/spreadsheets/d/AbC").is_err());
        assert!(export_url("https://evil.example/spreadsheets/d/AbC").is_err());
    }

    #[test]
    fn cleaning_names() {
        assert_eq!(clean("  Some  Pilot (retired) "), "Some Pilot");
        assert_eq!(clean("Some Corp (corp)"), "Some Corp (corp)");
        assert_eq!(clean("Who\u{2019}s There?"), "Who's There");
        assert_eq!(
            names("Alpha One, Beta Two\nAlpha one / x"),
            vec!["Alpha One", "Beta Two"]
        );
        assert_eq!(
            main_entity("~Bad Corp [corp]"),
            ("Bad Corp".into(), "corporation")
        );
        assert_eq!(
            main_entity("~Bad Alliance {alli}"),
            ("Bad Alliance".into(), "alliance")
        );
        assert_eq!(main_entity("~Bad Corp"), ("Bad Corp".into(), "corporation"));
        assert_eq!(main_entity("Pilot"), ("Pilot".into(), "character"));
    }

    #[test]
    fn parses_a_sheet() {
        let csv = "Title row,,,,\n\
                   Main/主号,Known Alts/小号,Discord/迪斯科,Reason/原因,Added By/添加人,Date Added/日期\n\
                   Bad Pilot,\"Alt One, Alt Two\",secret#1234,Stole stuff,Officer,2025-01-02\n\
                   ~Thief Corp (corp),,,Corp of thieves,Officer,\n\
                   ,,,,,\n";
        let rows = parse_sheet(csv).unwrap();
        let summary: Vec<(String, String, String)> = rows
            .iter()
            .map(|r| (r.name.clone(), r.entity_type.clone(), r.main_name.clone()))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("Bad Pilot".into(), "character".into(), "".into()),
                ("Alt One".into(), "character".into(), "Bad Pilot".into()),
                ("Alt Two".into(), "character".into(), "Bad Pilot".into()),
                ("Thief Corp".into(), "corporation".into(), "".into()),
            ]
        );
        assert_eq!(rows[0].reason, "Stole stuff");
        assert_eq!(rows[0].added_on, "2025-01-02");
        assert!(rows.iter().all(|r| !r.reason.contains("secret")));
        assert!(parse_sheet("a,b\n1,2\n").is_err());
    }
}
