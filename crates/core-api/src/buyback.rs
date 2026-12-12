// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Buyback (migration 0041, docs/design/buyback.md).
//!
//! - **Programs:** one per org unit. Members or leaders of the unit holding
//!   `ops.buyback.manage` (*Run buyback programs*) set it up; leading alone isn't enough: the character pilots contract to (one of the manager's own,
//!   sharing *Contracts*), where to contract, the share of the Jita buy price paid, and how long
//!   a quote holds.
//! - **Quotes:** a pilot in the unit pastes items (EVE's inventory copy, or `Name x 10` lines) and
//!   gets each item at `rate` of the best Jita 4-4 buy order (read from ESI, kept an hour).
//!   Accepting a quote gives a code to put in the contract's description.
//! - **Matching** (`ops.buyback.sweep`, every 5 minutes): the buyback character's contracts are
//!   read; an item exchange contract to it, from one of the pilot's characters, with the code in
//!   its description, is checked for price, items and time. The quote becomes *matched*, or a
//!   *problem* with the reasons. Open quotes with no contract expire.
//! - Settings changes, quotes, cancels and manual checks are written to the audit log.

use crate::{
    AppState,
    admin::{AdminError, audit, bad, db_error, not_found},
    client_ip::ClientIp,
    org, pilot, scopes,
    session::{self, CurrentAccount},
    tokens::{self, RefreshError},
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{delete, get, post, put},
};
use chrono::{DateTime, Utc};
use esi_engine::client::EsiError;
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;
use tokio::task::JoinSet;
use uuid::Uuid;

pub const MANAGE: &str = "ops.buyback.manage";
pub const SWEEP_QUEUE: &str = "ops.buyback.sweep";
pub const CONTRACTS_SCOPE: &str = "esi-contracts.read_character_contracts.v1";
const HUB: &str = "jita";
const FORGE_REGION: i64 = 10000002;
const JITA_4_4: i64 = 60003760;
const PRICE_TTL_MINUTES: i64 = 60;
/// ESI price reads in flight at once for one quote.
const PRICE_FETCHES: usize = 8;
/// How long a quote waits for ESI prices before answering with what it has. Well under
/// Cloudflare's 100-second proxy timeout.
const PRICE_DEADLINE: Duration = Duration::from_secs(40);
const MAX_TYPES: usize = 200;
const MAX_PASTE: usize = 100_000;
/// Expired quotes are still looked for this long, to flag a late contract.
const LATE_DAYS: i64 = 7;
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/buyback", get(overview))
        .route(
            "/buyback/units/{unit}",
            put(save_program).delete(remove_program),
        )
        .route("/buyback/programs/{id}", get(program_detail))
        .route("/buyback/places", get(search_places))
        .route("/buyback/programs/{id}/quote", post(quote))
        .route("/buyback/programs/{id}/quotes", get(program_quotes))
        .route("/buyback/programs/{id}/check", post(check_now))
        .route("/buyback/quotes/{id}", delete(cancel_quote))
}

// ---------------------------------------------------------------------------
// Pasted items
// ---------------------------------------------------------------------------

/// A quantity as EVE prints it in any locale: `1,000`, `1.000`, `1 000`, `1'000`. Pure.
fn parse_quantity(s: &str) -> Option<i64> {
    let digits: String = s
        .trim()
        .chars()
        .filter(|c| !matches!(c, ',' | '.' | ' ' | '\u{a0}' | '\'' | '\u{202f}'))
        .collect();
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|q: &i64| *q > 0)
}

/// Item names and quantities from a paste, merged by name (lower case). Pure.
///
/// - EVE's inventory copy: `Name<TAB>Quantity<TAB>Group…` (an empty quantity means 1).
/// - `Name x 10`, `Name x10`, `10 x Name`, `10 Name`, or just `Name`.
fn parse_items(text: &str) -> Vec<(String, i64)> {
    let mut out: BTreeMap<String, (String, i64)> = BTreeMap::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let (name, qty) = if line.contains('\t') {
            let mut cols = line.split('\t');
            let name = cols.next().unwrap_or("").trim();
            let qty = cols.next().and_then(parse_quantity).unwrap_or(1);
            (name.to_string(), qty)
        } else if let Some((n, q)) = line
            .rsplit_once(" x ")
            .or_else(|| line.rsplit_once(" x"))
            .and_then(|(n, q)| parse_quantity(q).map(|q| (n, q)))
        {
            (n.trim().to_string(), q)
        } else if let Some((q, n)) = line
            .split_once(' ')
            .and_then(|(q, n)| parse_quantity(q).map(|q| (q, n)))
        {
            (n.trim().trim_start_matches("x ").trim().to_string(), q)
        } else {
            (line.to_string(), 1)
        };
        if name.is_empty() {
            continue;
        }
        let e = out.entry(name.to_lowercase()).or_insert((name, 0));
        e.1 = e.1.saturating_add(qty);
    }
    out.into_values().collect()
}

// ---------------------------------------------------------------------------
// Who manages
// ---------------------------------------------------------------------------

struct Reach {
    members: BTreeSet<Uuid>,
    manageable: BTreeSet<Uuid>,
}

/// Who can do what. Running a program needs `ops.buyback.manage` (superadmins hold every
/// permission): holders run programs for the pages they belong to or lead. Leading a page
/// alone doesn't let anyone start one. Pure.
fn reach(members: Vec<Uuid>, led: Vec<Uuid>, manages: bool) -> Reach {
    let members: BTreeSet<Uuid> = members.into_iter().chain(led).collect();
    Reach {
        manageable: if manages {
            members.clone()
        } else {
            BTreeSet::new()
        },
        members,
    }
}

async fn reach_of(state: &AppState, viewer: &CurrentAccount) -> Result<Reach, AdminError> {
    let members = org::member_chain(&state.db, viewer.account_id)
        .await
        .map_err(db_error)?;
    let led = org::led_units(&state.db, viewer.account_id, viewer.is_superadmin)
        .await
        .map_err(db_error)?;
    Ok(reach(members, led, viewer.has_permission(MANAGE)))
}

/// The program's unit and whether it is enabled, if the viewer may quote with it; 404 otherwise.
async fn program_for(
    state: &AppState,
    reach: &Reach,
    id: Uuid,
) -> Result<(Uuid, bool), AdminError> {
    let row: Option<(Uuid, bool)> =
        sqlx::query_as("SELECT unit_id, enabled FROM buyback_programs WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(db_error)?;
    row.filter(|(u, _)| reach.members.contains(u) || reach.manageable.contains(u))
        .ok_or_else(|| not_found("Buyback program"))
}

/// Refuses anyone who can't run a program anywhere.
fn must_manage_any(reach: &Reach) -> Result<(), AdminError> {
    if reach.manageable.is_empty() {
        Err((
            StatusCode::FORBIDDEN,
            "Running buyback programs needs the Run buyback programs permission".to_string(),
        ))
    } else {
        Ok(())
    }
}

fn must_manage(reach: &Reach, unit: Uuid) -> Result<(), AdminError> {
    if reach.manageable.contains(&unit) {
        Ok(())
    } else {
        Err(not_found("Buyback program"))
    }
}

// ---------------------------------------------------------------------------
// Prices
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct Order {
    location_id: i64,
    price: f64,
}

/// The best buy price in Jita 4-4 among a region's orders; None when nobody buys there. Pure.
fn best_jita_buy(orders: &[Order]) -> Option<f64> {
    orders
        .iter()
        .filter(|o| o.location_id == JITA_4_4)
        .map(|o| o.price)
        .fold(None, |m: Option<f64>, p| Some(m.map_or(p, |m| m.max(p))))
}

/// Jita prices for a quote.
struct Prices {
    /// Best Jita 4-4 buy per type (None: nobody buys it there).
    known: HashMap<i32, Option<f64>>,
    /// Types not priced before the deadline, or whose ESI read failed. Pricing again picks up
    /// where this left off, because every price that arrived was stored.
    pending: Vec<i32>,
    /// Why the first failed read failed, if one did.
    error: Option<String>,
}

/// Runs `fetch` for every type, at most `limit` at a time, and stops waiting at `deadline`.
/// Returns what arrived, the types still missing (sorted) and the first error. Pure apart
/// from `fetch`.
async fn fetch_bounded<F, Fut>(
    types: &[i32],
    limit: usize,
    deadline: Duration,
    fetch: F,
) -> (HashMap<i32, Option<f64>>, Vec<i32>, Option<String>)
where
    F: Fn(i32) -> Fut,
    Fut: std::future::Future<Output = Result<Option<f64>, String>> + Send + 'static,
{
    let stop = tokio::time::Instant::now() + deadline;
    let mut queue = types.iter().copied();
    let mut running: JoinSet<(i32, Result<Option<f64>, String>)> = JoinSet::new();
    let mut known = HashMap::new();
    let mut error = None;
    let spawn = |running: &mut JoinSet<_>, t: i32| {
        let fut = fetch(t);
        running.spawn(async move { (t, fut.await) });
    };
    for t in queue.by_ref().take(limit.max(1)) {
        spawn(&mut running, t);
    }
    loop {
        match tokio::time::timeout_at(stop, running.join_next()).await {
            Ok(Some(Ok((t, Ok(price))))) => {
                known.insert(t, price);
            }
            Ok(Some(Ok((_, Err(e))))) => {
                error.get_or_insert(e);
            }
            // A panicked fetch: its type stays pending.
            Ok(Some(Err(_))) => {}
            Ok(None) => break,
            // Out of time: whatever is still running is dropped (stored prices are kept).
            Err(_) => break,
        }
        if let Some(t) = queue.next() {
            spawn(&mut running, t);
        }
    }
    running.abort_all();
    let mut pending: Vec<i32> = types
        .iter()
        .copied()
        .filter(|t| !known.contains_key(t))
        .collect();
    pending.sort_unstable();
    pending.dedup();
    (known, pending, error)
}

/// Reads one type's Jita buy price from ESI (every page of the region's buy orders for it)
/// and stores it.
async fn fetch_jita_buy(state: AppState, type_id: i32) -> Result<Option<f64>, String> {
    let path = format!("/markets/{FORGE_REGION}/orders?order_type=buy&type_id={type_id}");
    let orders: Vec<Order> = state
        .esi
        .get_all_x_pages::<Order>(&path, &format!("pilot-nocache:{path}"), None, None)
        .await
        .map_err(|e| pilot::describe(&e))?
        .map(|p| p.items)
        .unwrap_or_default();
    let best = best_jita_buy(&orders);
    sqlx::query(
        "INSERT INTO market_hub_prices (type_id, hub, buy_max, fetched_at)
         VALUES ($1, $2, $3, NOW())
         ON CONFLICT (type_id, hub) DO UPDATE SET buy_max = $3, fetched_at = NOW()",
    )
    .bind(type_id)
    .bind(HUB)
    .bind(best)
    .execute(&state.db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(best)
}

/// Best Jita 4-4 buy price per type, read from ESI when the stored one is older than an hour.
///
/// Prices are read several at a time and the request stops waiting after
/// [`PRICE_DEADLINE`], so a long paste can't hold the page (or a proxy's timeout) for
/// minutes. Types not priced in time come back as pending.
async fn jita_buy(state: &AppState, types: &[i32]) -> Result<Prices, AdminError> {
    let fresh: Vec<(i32, Option<f64>)> = sqlx::query_as(
        "SELECT type_id, buy_max FROM market_hub_prices
         WHERE hub = $1 AND type_id = ANY($2)
           AND fetched_at > NOW() - make_interval(mins => $3::int)",
    )
    .bind(HUB)
    .bind(types)
    .bind(PRICE_TTL_MINUTES as i32)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let mut known: HashMap<i32, Option<f64>> = fresh.into_iter().collect();
    let missing: Vec<i32> = types
        .iter()
        .copied()
        .filter(|t| !known.contains_key(t))
        .collect();
    if missing.is_empty() {
        return Ok(Prices {
            known,
            pending: Vec::new(),
            error: None,
        });
    }
    let (got, pending, error) = fetch_bounded(&missing, PRICE_FETCHES, PRICE_DEADLINE, |t| {
        fetch_jita_buy(state.clone(), t)
    })
    .await;
    if got.is_empty()
        && known.is_empty()
        && let Some(e) = &error
    {
        return Err(bad(format!("Could not read Jita prices: {e}")));
    }
    known.extend(got);
    Ok(Prices {
        known,
        pending,
        error,
    })
}

// ---------------------------------------------------------------------------
// GET /api/v1/buyback
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct ProgramRow {
    id: Uuid,
    unit_id: Uuid,
    unit_name: String,
    name: String,
    receiver_character_id: i64,
    receiver_name: Option<String>,
    location: String,
    rate_percent: i16,
    quote_hours: i16,
    enabled: bool,
    last_error: Option<String>,
    checked_at: Option<DateTime<Utc>>,
    #[sqlx(skip)]
    can_manage: bool,
}

#[derive(Serialize, sqlx::FromRow)]
struct QuoteRow {
    id: Uuid,
    program_id: Uuid,
    program_name: String,
    receiver_name: Option<String>,
    location: String,
    pilot_name: Option<String>,
    code: String,
    items: Value,
    total: i64,
    rate_percent: i16,
    status: String,
    problem: Option<String>,
    contract_id: Option<i64>,
    contract_status: Option<String>,
    created_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    matched_at: Option<DateTime<Utc>>,
}

macro_rules! quote_select {
    () => {
        "SELECT q.id, q.program_id, p.name AS program_name, rc.character_name AS receiver_name,
                p.location, m.character_name AS pilot_name, q.code, q.items, q.total,
                q.rate_percent, q.status, q.problem, q.contract_id, q.contract_status,
                q.created_at, q.expires_at, q.matched_at
         FROM buyback_quotes q
         JOIN buyback_programs p ON p.id = q.program_id
         LEFT JOIN characters rc ON rc.character_id = p.receiver_character_id
         LEFT JOIN characters m ON m.account_id = q.account_id AND m.is_main "
    };
}

#[derive(Serialize, sqlx::FromRow)]
struct UnitRow {
    id: Uuid,
    kind: String,
    name: String,
}

#[derive(Serialize, sqlx::FromRow)]
struct MyCharacter {
    character_id: i64,
    character_name: String,
    shares_contracts: bool,
    /// Can search stations and structures (Find stations and structures).
    shares_places: bool,
}

#[derive(Serialize)]
struct Overview {
    programs: Vec<ProgramRow>,
    quotes: Vec<QuoteRow>,
    /// Units the viewer can set a program up for.
    manageable_units: Vec<UnitRow>,
    characters: Vec<MyCharacter>,
}

async fn overview(
    State(state): State<AppState>,
    viewer: CurrentAccount,
) -> Result<Json<Overview>, AdminError> {
    let reach = reach_of(&state, &viewer).await?;
    let all: Vec<Uuid> = reach.members.union(&reach.manageable).copied().collect();
    let mut programs: Vec<ProgramRow> = sqlx::query_as(
        "SELECT p.id, p.unit_id, u.name AS unit_name, p.name, p.receiver_character_id,
                c.character_name AS receiver_name, p.location, p.rate_percent, p.quote_hours,
                p.enabled, p.last_error, p.checked_at
         FROM buyback_programs p JOIN org_units u ON u.id = p.unit_id
         LEFT JOIN characters c ON c.character_id = p.receiver_character_id
         WHERE p.unit_id = ANY($1)
         ORDER BY u.name",
    )
    .bind(&all)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    for p in &mut programs {
        p.can_manage = reach.manageable.contains(&p.unit_id);
    }
    // Pilots who don't manage a program don't see its errors or disabled state details.
    programs.retain(|p| p.enabled || p.can_manage);
    for p in programs.iter_mut().filter(|p| !p.can_manage) {
        p.last_error = None;
    }
    let quotes: Vec<QuoteRow> = sqlx::query_as(concat!(
        quote_select!(),
        "WHERE q.account_id = $1 ORDER BY q.created_at DESC LIMIT 200"
    ))
    .bind(viewer.account_id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let manageable: Vec<Uuid> = reach.manageable.iter().copied().collect();
    let manageable_units: Vec<UnitRow> = sqlx::query_as(
        "SELECT id, kind, name FROM org_units WHERE id = ANY($1)
         ORDER BY CASE kind WHEN 'corporation' THEN 0 WHEN 'alliance' THEN 1 ELSE 2 END, name",
    )
    .bind(&manageable)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let characters: Vec<MyCharacter> = sqlx::query_as(
        "SELECT c.character_id, c.character_name,
                COALESCE(t.status IN ('valid', 'missing_scopes') AND $2 = ANY(t.granted_scopes), FALSE)
                    AS shares_contracts,
                COALESCE(t.status IN ('valid', 'missing_scopes') AND $3 = ANY(t.granted_scopes), FALSE)
                    AS shares_places
         FROM characters c LEFT JOIN esi_tokens t USING (character_id)
         WHERE c.account_id = $1 ORDER BY c.is_main DESC, c.character_name",
    )
    .bind(viewer.account_id)
    .bind(CONTRACTS_SCOPE)
    .bind(scopes::SEARCH_STRUCTURES_SCOPE)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(Overview {
        programs,
        quotes,
        manageable_units,
        characters,
    }))
}

// ---------------------------------------------------------------------------
// PUT/DELETE /api/v1/buyback/units/{unit}
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProgramInput {
    name: String,
    receiver_character_id: i64,
    #[serde(default)]
    location: String,
    rate_percent: i16,
    quote_hours: i16,
    enabled: bool,
}

fn check_program(p: &ProgramInput) -> Result<(), String> {
    let name = p.name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err("Give the program a name (100 characters at most)".into());
    }
    if p.location.trim().chars().count() > 100 {
        return Err("The location is too long (100 characters at most)".into());
    }
    if !(1..=100).contains(&p.rate_percent) {
        return Err("The rate is a percentage from 1 to 100".into());
    }
    if !(1..=168).contains(&p.quote_hours) {
        return Err("Quotes hold from 1 hour to 7 days".into());
    }
    Ok(())
}

async fn save_program(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(unit): Path<Uuid>,
    Json(input): Json<ProgramInput>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    must_manage(&reach, unit)?;
    check_program(&input).map_err(bad)?;
    let current: Option<i64> =
        sqlx::query_scalar("SELECT receiver_character_id FROM buyback_programs WHERE unit_id = $1")
            .bind(unit)
            .fetch_optional(&state.db)
            .await
            .map_err(db_error)?;
    // A new buyback character must be one of the manager's own: they share its contracts.
    if current != Some(input.receiver_character_id) {
        let own: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM characters WHERE character_id = $1 AND account_id = $2)",
        )
        .bind(input.receiver_character_id)
        .bind(viewer.account_id)
        .fetch_one(&state.db)
        .await
        .map_err(db_error)?;
        if !own {
            return Err(bad(
                "The buyback character must be one of your own characters",
            ));
        }
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO buyback_programs (unit_id, name, receiver_character_id, location,
             rate_percent, quote_hours, enabled, updated_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT (unit_id) DO UPDATE SET name = $2, receiver_character_id = $3,
             location = $4, rate_percent = $5, quote_hours = $6, enabled = $7, updated_by = $8,
             updated_at = NOW(),
             last_error = CASE WHEN buyback_programs.receiver_character_id = $3
                               THEN buyback_programs.last_error END
         RETURNING id",
    )
    .bind(unit)
    .bind(input.name.trim())
    .bind(input.receiver_character_id)
    .bind(input.location.trim())
    .bind(input.rate_percent)
    .bind(input.quote_hours)
    .bind(input.enabled)
    .bind(viewer.account_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "buyback.program_saved",
        "buyback_program",
        id,
        json!({
            "unit_id": unit, "receiver_character_id": input.receiver_character_id,
            "rate_percent": input.rate_percent, "quote_hours": input.quote_hours,
            "enabled": input.enabled,
        }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_program(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(unit): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    must_manage(&reach, unit)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let id: Option<Uuid> =
        sqlx::query_scalar("DELETE FROM buyback_programs WHERE unit_id = $1 RETURNING id")
            .bind(unit)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
    let id = id.ok_or_else(|| not_found("Buyback program"))?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "buyback.program_deleted",
        "buyback_program",
        id,
        json!({ "unit_id": unit }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// POST /api/v1/buyback/programs/{id}/quote
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QuoteInput {
    items: String,
    /// False: price only. True: keep the quote and give a code.
    #[serde(default)]
    accept: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct QuotedItem {
    type_id: i32,
    name: String,
    quantity: i64,
    /// What the program pays per unit (rate × Jita buy); 0 when nobody buys it in Jita.
    unit_price: f64,
    jita_buy: Option<f64>,
}

#[derive(Serialize)]
struct QuoteView {
    items: Vec<QuotedItem>,
    total: i64,
    rate_percent: i16,
    unknown: Vec<String>,
    /// Items nobody buys in Jita: leave them out of the contract.
    not_bought: Vec<String>,
    /// Items whose Jita price didn't arrive in time: pricing again finishes them.
    pending: Vec<String>,
    /// Why an ESI price read failed, when one did and items are still pending.
    price_error: Option<String>,
    /// Set when accepted.
    quote: Option<QuoteRow>,
}

fn random_code() -> String {
    // 32 letters and digits, so a byte modulo 32 is unbiased.
    let mut buf = [0u8; 8];
    rand::rng().fill_bytes(&mut buf);
    let tail: String = buf
        .iter()
        .map(|b| CODE_ALPHABET[usize::from(*b) % CODE_ALPHABET.len()] as char)
        .collect();
    format!("BB-{tail}")
}

/// The whole-ISK total of a quote. Pure.
fn total_of(items: &[QuotedItem]) -> i64 {
    items
        .iter()
        .map(|i| i.unit_price * i.quantity as f64)
        .sum::<f64>()
        .floor() as i64
}

async fn quote(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<QuoteInput>,
) -> Result<Json<QuoteView>, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    let (_, enabled) = program_for(&state, &reach, id).await?;
    if !enabled {
        return Err(bad("This buyback program is paused"));
    }
    if input.items.len() > MAX_PASTE {
        return Err(bad("That paste is too long"));
    }
    let lines = parse_items(&input.items);
    if lines.is_empty() {
        return Err(bad("Paste the items to sell"));
    }
    let lower: Vec<String> = lines.iter().map(|(n, _)| n.to_lowercase()).collect();
    let found: Vec<(String, i32, String)> = sqlx::query_as(
        "SELECT DISTINCT ON (lower(name)) lower(name), type_id, name FROM sde_types
         WHERE lower(name) = ANY($1) AND published
         ORDER BY lower(name), type_id",
    )
    .bind(&lower)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let by: HashMap<&str, (i32, &str)> = found
        .iter()
        .map(|(l, t, n)| (l.as_str(), (*t, n.as_str())))
        .collect();
    let unknown: Vec<String> = lines
        .iter()
        .filter(|(n, _)| !by.contains_key(n.to_lowercase().as_str()))
        .map(|(n, _)| n.clone())
        .collect();
    let mut merged: BTreeMap<i32, (String, i64)> = BTreeMap::new();
    for (n, q) in &lines {
        if let Some((t, name)) = by.get(n.to_lowercase().as_str()) {
            let e = merged.entry(*t).or_insert((name.to_string(), 0));
            e.1 = e.1.saturating_add(*q);
        }
    }
    if merged.len() > MAX_TYPES {
        return Err(bad(format!(
            "{MAX_TYPES} different items at most per quote"
        )));
    }
    let rate: i16 = sqlx::query_scalar("SELECT rate_percent FROM buyback_programs WHERE id = $1")
        .bind(id)
        .fetch_one(&state.db)
        .await
        .map_err(db_error)?;
    let types: Vec<i32> = merged.keys().copied().collect();
    let prices = jita_buy(&state, &types).await?;
    let pending: Vec<String> = prices
        .pending
        .iter()
        .filter_map(|t| merged.get(t).map(|(name, _)| name.clone()))
        .collect();
    let items: Vec<QuotedItem> = merged
        .into_iter()
        .filter(|(t, _)| prices.known.contains_key(t))
        .map(|(t, (name, quantity))| {
            let jita = prices.known.get(&t).copied().flatten();
            QuotedItem {
                type_id: t,
                name,
                quantity,
                unit_price: jita.map(|p| p * f64::from(rate) / 100.0).unwrap_or(0.0),
                jita_buy: jita,
            }
        })
        .collect();
    let not_bought: Vec<String> = items
        .iter()
        .filter(|i| i.jita_buy.is_none())
        .map(|i| i.name.clone())
        .collect();
    let total = total_of(&items);
    let mut view = QuoteView {
        items,
        total,
        rate_percent: rate,
        unknown,
        not_bought,
        pending,
        price_error: prices.error.filter(|_| !prices.pending.is_empty()),
        quote: None,
    };
    if !input.accept {
        return Ok(Json(view));
    }
    if !view.unknown.is_empty() {
        return Err(bad(format!(
            "EVE has no item called: {}. Fix or remove those lines first.",
            view.unknown.join(", ")
        )));
    }
    if !view.pending.is_empty() {
        return Err(bad(format!(
            "Sovrel is still getting Jita prices for: {}. Price it again in a moment.",
            view.pending.join(", ")
        )));
    }
    if !view.not_bought.is_empty() {
        return Err(bad(format!(
            "Nobody buys these in Jita, so the program can't price them: {}. Remove them first.",
            view.not_bought.join(", ")
        )));
    }
    if view.total <= 0 {
        return Err(bad("Those items are worth nothing at Jita buy"));
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let code = random_code();
    let quote_id: Uuid = sqlx::query_scalar(
        "INSERT INTO buyback_quotes (program_id, account_id, code, items, total, rate_percent,
             expires_at)
         SELECT $1, $2, $3, $4, $5, $6, NOW() + make_interval(hours => quote_hours)
         FROM buyback_programs WHERE id = $1
         RETURNING id",
    )
    .bind(id)
    .bind(viewer.account_id)
    .bind(&code)
    .bind(json!(view.items))
    .bind(view.total)
    .bind(rate)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "buyback.quoted",
        "buyback_quote",
        quote_id,
        json!({ "program_id": id, "code": code, "total": view.total, "types": view.items.len() }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    view.quote = sqlx::query_as(concat!(quote_select!(), "WHERE q.id = $1"))
        .bind(quote_id)
        .fetch_optional(&state.db)
        .await
        .map_err(db_error)?;
    Ok(Json(view))
}

// ---------------------------------------------------------------------------
// DELETE /api/v1/buyback/quotes/{id}: the pilot cancels an open quote
// ---------------------------------------------------------------------------

async fn cancel_quote(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT status, code FROM buyback_quotes WHERE id = $1 AND account_id = $2 FOR UPDATE",
    )
    .bind(id)
    .bind(viewer.account_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let (status, code) = row.ok_or_else(|| not_found("Quote"))?;
    if status != "open" {
        return Err(bad("Only an open quote can be cancelled"));
    }
    sqlx::query("DELETE FROM buyback_quotes WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "buyback.quote_cancelled",
        "buyback_quote",
        id,
        json!({ "code": code }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// GET /api/v1/buyback/programs/{id}/quotes: managers
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct StatusQuery {
    #[serde(default)]
    status: Option<String>,
}

#[derive(Serialize)]
struct ProgramQuotes {
    quotes: Vec<QuoteRow>,
    open: i64,
    problems: i64,
    matched_30d_isk: i64,
}

async fn program_quotes(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Path(id): Path<Uuid>,
    Query(q): Query<StatusQuery>,
) -> Result<Json<ProgramQuotes>, AdminError> {
    let reach = reach_of(&state, &viewer).await?;
    let (unit, _) = program_for(&state, &reach, id).await?;
    must_manage(&reach, unit)?;
    let status = match q.status.as_deref() {
        None | Some("") | Some("all") => None,
        Some(s @ ("open" | "matched" | "problem" | "expired")) => Some(s),
        Some(_) => return Err(bad("Unknown status")),
    };
    let quotes: Vec<QuoteRow> = sqlx::query_as(concat!(
        quote_select!(),
        "WHERE q.program_id = $1 AND ($2::text IS NULL OR q.status = $2)
         ORDER BY CASE q.status WHEN 'problem' THEN 0 WHEN 'open' THEN 1 ELSE 2 END,
                  q.created_at DESC
         LIMIT 1000"
    ))
    .bind(id)
    .bind(status)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let (open, problems, matched_30d_isk): (i64, i64, i64) = sqlx::query_as(
        "SELECT COUNT(*) FILTER (WHERE status = 'open'),
                COUNT(*) FILTER (WHERE status = 'problem'),
                COALESCE(SUM(total) FILTER (WHERE status = 'matched'
                                            AND matched_at > NOW() - INTERVAL '30 days'), 0)::bigint
         FROM buyback_quotes WHERE program_id = $1",
    )
    .bind(id)
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(ProgramQuotes {
        quotes,
        open,
        problems,
        matched_30d_isk,
    }))
}

// ---------------------------------------------------------------------------
// GET /api/v1/buyback/programs/{id}: a program's page (managers)
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct TopItem {
    type_id: i32,
    name: String,
    quantity: i64,
    isk: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct TopSeller {
    pilot_name: Option<String>,
    quotes: i64,
    isk: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct Day {
    day: chrono::NaiveDate,
    quotes: i64,
    isk: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct Stats {
    open: i64,
    open_isk: i64,
    problems: i64,
    matched_30d: i64,
    matched_30d_isk: i64,
    matched_isk: i64,
    sellers_30d: i64,
    expired_30d: i64,
}

#[derive(Serialize)]
struct ProgramDetail {
    program: ProgramRow,
    stats: Stats,
    /// Matched in the last 30 days, by ISK paid.
    top_items: Vec<TopItem>,
    top_sellers: Vec<TopSeller>,
    /// Matched ISK per day for the last 30 days (days with none left out).
    days: Vec<Day>,
}

async fn program_detail(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Path(id): Path<Uuid>,
) -> Result<Json<ProgramDetail>, AdminError> {
    let reach = reach_of(&state, &viewer).await?;
    let (unit, _) = program_for(&state, &reach, id).await?;
    must_manage(&reach, unit)?;
    let mut program: ProgramRow = sqlx::query_as(
        "SELECT p.id, p.unit_id, u.name AS unit_name, p.name, p.receiver_character_id,
                c.character_name AS receiver_name, p.location, p.rate_percent, p.quote_hours,
                p.enabled, p.last_error, p.checked_at
         FROM buyback_programs p JOIN org_units u ON u.id = p.unit_id
         LEFT JOIN characters c ON c.character_id = p.receiver_character_id
         WHERE p.id = $1",
    )
    .bind(id)
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    program.can_manage = true;
    let stats: Stats = sqlx::query_as(
        "SELECT COUNT(*) FILTER (WHERE status = 'open') AS open,
                COALESCE(SUM(total) FILTER (WHERE status = 'open'), 0)::bigint AS open_isk,
                COUNT(*) FILTER (WHERE status = 'problem') AS problems,
                COUNT(*) FILTER (WHERE status = 'matched' AND matched_at > NOW() - INTERVAL '30 days')
                    AS matched_30d,
                COALESCE(SUM(total) FILTER (WHERE status = 'matched'
                                            AND matched_at > NOW() - INTERVAL '30 days'), 0)::bigint
                    AS matched_30d_isk,
                COALESCE(SUM(total) FILTER (WHERE status = 'matched'), 0)::bigint AS matched_isk,
                COUNT(DISTINCT account_id) FILTER (WHERE status = 'matched'
                                                   AND matched_at > NOW() - INTERVAL '30 days')
                    AS sellers_30d,
                COUNT(*) FILTER (WHERE status = 'expired' AND expires_at > NOW() - INTERVAL '30 days')
                    AS expired_30d
         FROM buyback_quotes WHERE program_id = $1",
    )
    .bind(id)
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    let top_items: Vec<TopItem> = sqlx::query_as(
        "SELECT (i->>'type_id')::int AS type_id, MAX(i->>'name') AS name,
                SUM((i->>'quantity')::bigint)::bigint AS quantity,
                FLOOR(SUM((i->>'quantity')::float8 * (i->>'unit_price')::float8))::bigint AS isk
         FROM buyback_quotes q, jsonb_array_elements(q.items) i
         WHERE q.program_id = $1 AND q.status = 'matched'
           AND q.matched_at > NOW() - INTERVAL '30 days'
         GROUP BY 1 ORDER BY isk DESC LIMIT 10",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let top_sellers: Vec<TopSeller> = sqlx::query_as(
        "SELECT m.character_name AS pilot_name, COUNT(*) AS quotes,
                SUM(q.total)::bigint AS isk
         FROM buyback_quotes q
         LEFT JOIN characters m ON m.account_id = q.account_id AND m.is_main
         WHERE q.program_id = $1 AND q.status = 'matched'
           AND q.matched_at > NOW() - INTERVAL '30 days'
         GROUP BY q.account_id, m.character_name ORDER BY isk DESC LIMIT 10",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let days: Vec<Day> = sqlx::query_as(
        "SELECT (matched_at AT TIME ZONE 'UTC')::date AS day, COUNT(*) AS quotes,
                SUM(total)::bigint AS isk
         FROM buyback_quotes
         WHERE program_id = $1 AND status = 'matched' AND matched_at > NOW() - INTERVAL '30 days'
         GROUP BY 1 ORDER BY 1",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(ProgramDetail {
        program,
        stats,
        top_items,
        top_sellers,
        days,
    }))
}

// ---------------------------------------------------------------------------
// GET /api/v1/buyback/places?character_id=&q=: find a station or structure (managers)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct PlaceQuery {
    character_id: i64,
    q: String,
}

#[derive(Serialize, Debug, PartialEq)]
struct Place {
    id: i64,
    name: String,
    /// "station" or "structure".
    kind: &'static str,
}

#[derive(Deserialize, Default)]
struct SearchHits {
    #[serde(default)]
    station: Vec<i64>,
    #[serde(default)]
    structure: Vec<i64>,
}

/// Search results per kind, at most this many each.
const MAX_PLACES: usize = 20;

/// Places sorted by name, stations first on a tie; names the search didn't match left out
/// (ESI matches anywhere in the name, and so does this). Pure.
fn places_from(
    q: &str,
    stations: HashMap<i64, String>,
    structures: HashMap<i64, String>,
) -> Vec<Place> {
    let needle = q.to_lowercase();
    let mut out: Vec<Place> = stations
        .into_iter()
        .map(|(id, name)| Place {
            id,
            name,
            kind: "station",
        })
        .chain(structures.into_iter().map(|(id, name)| Place {
            id,
            name,
            kind: "structure",
        }))
        .filter(|p| p.name.to_lowercase().contains(&needle))
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name).then(a.kind.cmp(b.kind)));
    out
}

async fn search_places(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Query(query): Query<PlaceQuery>,
) -> Result<Json<Vec<Place>>, AdminError> {
    let reach = reach_of(&state, &viewer).await?;
    must_manage_any(&reach)?;
    let q = query.q.trim();
    if q.chars().count() < 3 || q.chars().count() > 100 {
        return Err(bad("Type at least 3 letters of the station or structure"));
    }
    let granted: Option<Vec<String>> = sqlx::query_scalar(
        "SELECT t.granted_scopes FROM characters c
         LEFT JOIN esi_tokens t ON t.character_id = c.character_id
                                AND t.status IN ('valid', 'missing_scopes')
         WHERE c.character_id = $1 AND c.account_id = $2",
    )
    .bind(query.character_id)
    .bind(viewer.account_id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?
    .ok_or_else(|| not_found("Character"))?;
    let granted = granted.unwrap_or_default();
    if !granted.iter().any(|s| s == scopes::SEARCH_STRUCTURES_SCOPE) {
        return Err(bad(
            "That character doesn't share Find stations and structures. Share it, then search again.",
        ));
    }
    let token = tokens::access_token(&state, query.character_id)
        .await
        .map_err(|_| bad("That character's EVE login stopped working. Sign in with it again."))?
        .token;
    let search: String = url::form_urlencoded::byte_serialize(q.as_bytes()).collect();
    let hits: SearchHits = pilot::esi_get(
        &state,
        &format!(
            "/characters/{}/search?categories=station,structure&search={search}&strict=false",
            query.character_id
        ),
        Some(&token),
    )
    .await
    .map_err(|e| bad(format!("EVE search failed: {}", pilot::describe(&e))))?;
    let station_ids: Vec<i64> = hits.station.into_iter().take(MAX_PLACES).collect();
    let stations: HashMap<i64, String> =
        esi_engine::structures::resolve_stations(&state.names, &station_ids)
            .await
            .map_err(db_error)?
            .into_iter()
            .map(|(id, n)| (id, n.name))
            .collect();
    let asks: Vec<esi_engine::structures::StructureAsk> = hits
        .structure
        .into_iter()
        .take(MAX_PLACES)
        .map(|structure_id| esi_engine::structures::StructureAsk {
            structure_id,
            solar_system_id: None,
        })
        .collect();
    let structure_token = granted
        .iter()
        .any(|s| s == scopes::STRUCTURE_NAMES_SCOPE)
        .then_some(token.as_str());
    let structures = state
        .names
        .resolve_structures(query.character_id, structure_token, &asks)
        .await
        .map_err(db_error)?
        .names;
    Ok(Json(places_from(q, stations, structures)))
}

// ---------------------------------------------------------------------------
// Matching contracts
// ---------------------------------------------------------------------------

#[derive(Deserialize, Clone)]
struct EsiContract {
    contract_id: i64,
    #[serde(rename = "type")]
    kind: String,
    status: String,
    issuer_id: i64,
    assignee_id: Option<i64>,
    date_issued: DateTime<Utc>,
    price: Option<f64>,
    title: Option<String>,
}

#[derive(Deserialize)]
struct EsiContractItem {
    type_id: i32,
    quantity: i64,
    is_included: bool,
}

/// What is wrong with a contract for a quote; empty when it matches. Pure.
fn contract_problems(
    quoted: &[QuotedItem],
    total: i64,
    expires_at: DateTime<Utc>,
    contract: &EsiContract,
    items: &[EsiContractItem],
) -> Vec<String> {
    let mut out = Vec::new();
    if contract.date_issued > expires_at {
        out.push("Made after the quote expired".to_string());
    }
    let price = contract.price.unwrap_or(0.0).round() as i64;
    if price != total {
        out.push(format!("Asks {price} ISK; the quote is {total} ISK"));
    }
    let mut want: BTreeMap<i32, i64> = BTreeMap::new();
    for i in quoted {
        *want.entry(i.type_id).or_default() += i.quantity;
    }
    let mut got: BTreeMap<i32, i64> = BTreeMap::new();
    let mut asks_back = false;
    for i in items {
        if i.is_included {
            *got.entry(i.type_id).or_default() += i.quantity;
        } else {
            asks_back = true;
        }
    }
    if asks_back {
        out.push("Asks for items in return".to_string());
    }
    let names: HashMap<i32, &str> = quoted
        .iter()
        .map(|i| (i.type_id, i.name.as_str()))
        .collect();
    for (t, q) in &want {
        let g = got.get(t).copied().unwrap_or(0);
        if g != *q {
            out.push(format!(
                "{}: {g} in the contract, {q} quoted",
                names.get(t).copied().unwrap_or("?")
            ));
        }
    }
    let extra = got.keys().filter(|t| !want.contains_key(t)).count();
    if extra > 0 {
        out.push(format!("{extra} item type(s) that weren't quoted"));
    }
    out
}

/// The contract for a quote: an item exchange to the buyback character, from one of the pilot's
/// characters, made after the quote, with the code in its description. Pure.
fn find_contract<'a>(
    contracts: &'a [EsiContract],
    receiver: i64,
    issuers: &[i64],
    code: &str,
    created_at: DateTime<Utc>,
) -> Option<&'a EsiContract> {
    contracts
        .iter()
        .filter(|c| {
            c.kind == "item_exchange"
                && c.assignee_id == Some(receiver)
                && issuers.contains(&c.issuer_id)
                && c.date_issued >= created_at - chrono::Duration::minutes(5)
                && c.title
                    .as_deref()
                    .is_some_and(|t| t.to_uppercase().contains(code))
        })
        .max_by_key(|c| c.date_issued)
}

#[derive(Default)]
pub struct SweepReport {
    pub programs: usize,
    pub matched: usize,
    pub problems: usize,
    pub expired: u64,
    pub failed: usize,
}

#[derive(sqlx::FromRow)]
struct OpenQuote {
    id: Uuid,
    account_id: Uuid,
    code: String,
    items: Value,
    total: i64,
    created_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
}

/// Checks one program's open (and recently expired) quotes against its contracts.
async fn check_program_contracts(
    state: &AppState,
    program: Uuid,
    report: &mut SweepReport,
) -> Result<(), String> {
    let db = &state.db;
    let (receiver, shares): (i64, bool) = sqlx::query_as(
        "SELECT p.receiver_character_id,
                COALESCE(t.status IN ('valid', 'missing_scopes') AND $2 = ANY(t.granted_scopes), FALSE)
         FROM buyback_programs p LEFT JOIN esi_tokens t ON t.character_id = p.receiver_character_id
         WHERE p.id = $1",
    )
    .bind(program)
    .bind(CONTRACTS_SCOPE)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;
    let fail = |msg: String| async move {
        sqlx::query(
            "UPDATE buyback_programs SET last_error = $2, checked_at = NOW() WHERE id = $1",
        )
        .bind(program)
        .bind(&msg)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
        Err::<(), String>(msg)
    };
    if !shares {
        return fail(
            "The buyback character doesn't share Contracts. Share it from the buyback page.".into(),
        )
        .await;
    }
    let token = match tokens::access_token(state, receiver).await {
        Ok(t) => t.token,
        Err(RefreshError::Transient(e)) => return Err(format!("Could not reach EVE: {e}")),
        Err(_) => {
            return fail(
                "The buyback character's EVE login stopped working. Sign in with it again.".into(),
            )
            .await;
        }
    };
    let contracts: Vec<EsiContract> =
        match pilot::get_pages(state, &format!("/characters/{receiver}/contracts"), &token).await {
            Ok(c) => c,
            Err(EsiError::TokenInvalid) => {
                return fail(
                    "EVE refused the buyback character's contracts. Share Contracts again.".into(),
                )
                .await;
            }
            Err(e) => return Err(pilot::describe(&e)),
        };
    let quotes: Vec<OpenQuote> = sqlx::query_as(
        "SELECT id, account_id, code, items, total, created_at, expires_at FROM buyback_quotes
         WHERE program_id = $1
           AND (status = 'open'
                OR (status = 'expired' AND expires_at > NOW() - make_interval(days => $2::int)))",
    )
    .bind(program)
    .bind(LATE_DAYS as i32)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    let mut unread: Vec<String> = Vec::new();
    for OpenQuote {
        id,
        account_id: account,
        code,
        items,
        total,
        created_at,
        expires_at,
    } in quotes
    {
        let issuers: Vec<i64> =
            sqlx::query_scalar("SELECT character_id FROM characters WHERE account_id = $1")
                .bind(account)
                .fetch_all(db)
                .await
                .map_err(|e| e.to_string())?;
        let Some(contract) = find_contract(&contracts, receiver, &issuers, &code, created_at)
        else {
            continue;
        };
        // One contract that can't be read must not hold up every other quote of the program:
        // note it and go on; the next sweep tries it again.
        let contract_items: Vec<EsiContractItem> = match pilot::esi_get(
            state,
            &format!(
                "/characters/{receiver}/contracts/{}/items",
                contract.contract_id
            ),
            Some(&token),
        )
        .await
        {
            Ok(i) => i,
            Err(e) => {
                unread.push(format!("{code}: {}", pilot::describe(&e)));
                continue;
            }
        };
        let quoted: Vec<QuotedItem> = match serde_json::from_value(items) {
            Ok(q) => q,
            Err(e) => {
                unread.push(format!("{code}: {e}"));
                continue;
            }
        };
        let problems = contract_problems(&quoted, total, expires_at, contract, &contract_items);
        let matched = problems.is_empty();
        sqlx::query(
            "UPDATE buyback_quotes SET status = $2, problem = $3, contract_id = $4,
                 contract_status = $5, matched_at = CASE WHEN $2 = 'matched' THEN NOW() END
             WHERE id = $1",
        )
        .bind(id)
        .bind(if matched { "matched" } else { "problem" })
        .bind((!matched).then(|| problems.join("; ")))
        .bind(contract.contract_id)
        .bind(&contract.status)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
        if matched {
            report.matched += 1;
        } else {
            report.problems += 1;
        }
    }
    // Keep the status of matched contracts current (outstanding → finished) for a while.
    for c in &contracts {
        sqlx::query(
            "UPDATE buyback_quotes SET contract_status = $3
             WHERE program_id = $1 AND contract_id = $2 AND contract_status IS DISTINCT FROM $3",
        )
        .bind(program)
        .bind(c.contract_id)
        .bind(&c.status)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    }
    if !unread.is_empty() {
        return fail(format!(
            "Could not read the items of {} contract(s), will try again: {}",
            unread.len(),
            unread.join("; ")
        ))
        .await;
    }
    sqlx::query("UPDATE buyback_programs SET last_error = NULL, checked_at = NOW() WHERE id = $1")
        .bind(program)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// `ops.buyback.sweep`: expires quotes with no contract and checks programs with quotes to match.
pub async fn sweep(state: &AppState) -> Result<SweepReport, String> {
    let db = &state.db;
    let mut report = SweepReport::default();
    // Look once more before expiring, so a contract made just in time still matches.
    let due: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT program_id FROM buyback_quotes
         WHERE status = 'open'
            OR (status = 'expired' AND expires_at > NOW() - make_interval(days => $1::int))
         LIMIT 50",
    )
    .bind(LATE_DAYS as i32)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    for program in due {
        report.programs += 1;
        if let Err(e) = check_program_contracts(state, program, &mut report).await {
            report.failed += 1;
            tracing::warn!(%program, error = %e, "Buyback contracts not checked");
        }
    }
    report.expired = sqlx::query(
        "UPDATE buyback_quotes SET status = 'expired' WHERE status = 'open' AND expires_at <= NOW()",
    )
    .execute(db)
    .await
    .map_err(|e| e.to_string())?
    .rows_affected();
    sqlx::query("DELETE FROM market_hub_prices WHERE fetched_at < NOW() - INTERVAL '7 days'")
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(report)
}

/// POST /api/v1/buyback/programs/{id}/check: managers check contracts now.
async fn check_now(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    let (unit, _) = program_for(&state, &reach, id).await?;
    must_manage(&reach, unit)?;
    let mut report = SweepReport::default();
    let result = check_program_contracts(&state, id, &mut report).await;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "buyback.checked",
        "buyback_program",
        id,
        json!({ "matched": report.matched, "problems": report.problems, "error": result.as_ref().err() }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    result.map_err(bad)?;
    Ok(Json(
        json!({ "matched": report.matched, "problems": report.problems }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pastes_are_parsed() {
        let paste = "Tritanium\t1,000\tMineral\t\t\t10 m3\n\
                     Pyerite\t2.500\tMineral\n\
                     Hammerhead II x 5\n\
                     Warrior II x3\n\
                     10 Spike L\n\
                     Damage Control II\n\
                     tritanium\t500\n\
                     Nanite Repair Paste\t\tCommodity\n\n";
        assert_eq!(
            parse_items(paste),
            vec![
                ("Damage Control II".to_string(), 1),
                ("Hammerhead II".to_string(), 5),
                ("Nanite Repair Paste".to_string(), 1),
                ("Pyerite".to_string(), 2500),
                ("Spike L".to_string(), 10),
                ("Tritanium".to_string(), 1500),
                ("Warrior II".to_string(), 3),
            ]
        );
        assert_eq!(parse_quantity("1 000 000"), Some(1_000_000));
        assert_eq!(parse_quantity("0"), None);
        assert_eq!(parse_quantity("abc"), None);
        // A name ending in a number isn't taken for a quantity without " x".
        assert_eq!(
            parse_items("1MN Afterburner II"),
            vec![("1MN Afterburner II".to_string(), 1)]
        );
    }

    fn item(t: i32, q: i64) -> QuotedItem {
        QuotedItem {
            type_id: t,
            name: format!("Type {t}"),
            quantity: q,
            unit_price: 1.0,
            jita_buy: Some(1.0),
        }
    }

    fn contract(price: f64, issued: DateTime<Utc>, title: &str) -> EsiContract {
        EsiContract {
            contract_id: 1,
            kind: "item_exchange".into(),
            status: "outstanding".into(),
            issuer_id: 10,
            assignee_id: Some(99),
            date_issued: issued,
            price: Some(price),
            title: Some(title.into()),
        }
    }

    #[test]
    fn contracts_are_checked() {
        let now = Utc::now();
        let quoted = vec![item(34, 1000), item(35, 500)];
        let good = vec![
            EsiContractItem {
                type_id: 34,
                quantity: 600,
                is_included: true,
            },
            EsiContractItem {
                type_id: 34,
                quantity: 400,
                is_included: true,
            },
            EsiContractItem {
                type_id: 35,
                quantity: 500,
                is_included: true,
            },
        ];
        let c = contract(1500.0, now, "BB-ABC");
        assert!(
            contract_problems(&quoted, 1500, now + chrono::Duration::hours(1), &c, &good)
                .is_empty()
        );
        let late = contract_problems(&quoted, 1500, now - chrono::Duration::hours(1), &c, &good);
        assert_eq!(late, vec!["Made after the quote expired".to_string()]);
        let cheap = contract(1400.0, now, "BB-ABC");
        assert_eq!(
            contract_problems(&quoted, 1500, now, &cheap, &good).len(),
            1
        );
        let short = vec![
            EsiContractItem {
                type_id: 34,
                quantity: 999,
                is_included: true,
            },
            EsiContractItem {
                type_id: 35,
                quantity: 500,
                is_included: true,
            },
            EsiContractItem {
                type_id: 36,
                quantity: 1,
                is_included: true,
            },
            EsiContractItem {
                type_id: 37,
                quantity: 1,
                is_included: false,
            },
        ];
        let p = contract_problems(&quoted, 1500, now, &c, &short);
        assert_eq!(p.len(), 3, "{p:?}");
    }

    #[test]
    fn contracts_are_found_by_code() {
        let now = Utc::now();
        let mut other = contract(1.0, now, "BB-ABC");
        other.issuer_id = 11;
        let mut courier = contract(1.0, now, "BB-ABC");
        courier.kind = "courier".into();
        let old = contract(1.0, now - chrono::Duration::days(1), "bb-abc");
        let mine = contract(1.0, now, "Buyback bb-abc thanks");
        let list = vec![other, courier, old, mine];
        let found = find_contract(&list, 99, &[10], "BB-ABC", now - chrono::Duration::hours(1));
        assert_eq!(
            found.map(|c| c.title.clone()),
            Some(Some("Buyback bb-abc thanks".into()))
        );
        assert!(find_contract(&list, 98, &[10], "BB-ABC", now).is_none());
    }

    #[test]
    fn totals_round_down_and_codes_are_random() {
        let mut a = item(1, 3);
        a.unit_price = 0.9;
        assert_eq!(total_of(&[a]), 2);
        let (x, y) = (random_code(), random_code());
        assert!(x.starts_with("BB-") && x.len() == 11 && x != y);
    }

    #[test]
    fn best_buy_is_jita_4_4_only() {
        let orders = vec![
            Order {
                location_id: JITA_4_4,
                price: 4.0,
            },
            Order {
                location_id: 60008494,
                price: 9.0,
            },
            Order {
                location_id: JITA_4_4,
                price: 5.5,
            },
        ];
        assert_eq!(best_jita_buy(&orders), Some(5.5));
        assert_eq!(best_jita_buy(&orders[1..2]), None);
        assert_eq!(best_jita_buy(&[]), None);
    }

    /// Regression: prices were read one type at a time with no limit on the total, so a long
    /// paste kept "Price it" waiting for minutes (and past Cloudflare's proxy timeout).
    #[tokio::test(start_paused = true)]
    async fn prices_are_read_in_parallel_and_stop_at_the_deadline() {
        let types: Vec<i32> = (1..=80).collect();
        let started = tokio::time::Instant::now();
        let (known, pending, error) =
            fetch_bounded(&types, 8, Duration::from_secs(40), |t| async move {
                tokio::time::sleep(Duration::from_secs(1)).await;
                Ok(Some(f64::from(t)))
            })
            .await;
        assert_eq!(known.len(), 80);
        assert!(pending.is_empty() && error.is_none());
        // 80 one-second reads, 8 at a time: 10 seconds, not 80.
        assert_eq!(started.elapsed().as_secs(), 10);

        // Slow ESI: whatever isn't back by the deadline is pending, and the call returns.
        let started = tokio::time::Instant::now();
        let (known, pending, _) =
            fetch_bounded(&types, 8, Duration::from_secs(40), |t| async move {
                tokio::time::sleep(Duration::from_secs(if t <= 8 { 1 } else { 600 })).await;
                Ok(None)
            })
            .await;
        assert_eq!(started.elapsed().as_secs(), 40);
        assert_eq!(known.len(), 8);
        assert_eq!(pending, (9..=80).collect::<Vec<_>>());

        // A failed read leaves its type pending and reports why; the others still arrive.
        let (known, pending, error) =
            fetch_bounded(&types[..3], 8, Duration::from_secs(40), |t| async move {
                if t == 2 {
                    Err("ESI returned status 503".to_string())
                } else {
                    Ok(Some(1.0))
                }
            })
            .await;
        assert_eq!(known.len(), 2);
        assert_eq!(pending, vec![2]);
        assert_eq!(error.as_deref(), Some("ESI returned status 503"));
    }

    /// Decided rule: running a program needs the permission. Leading a page alone isn't enough.
    #[test]
    fn only_permission_holders_run_programs() {
        let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let leader = reach(vec![a], vec![b], false);
        assert!(leader.manageable.is_empty());
        assert!(must_manage(&leader, b).is_err());
        assert!(must_manage_any(&leader).is_err());
        // A leader still sees (and can sell to) the programs of the pages they lead.
        assert_eq!(leader.members, BTreeSet::from([a, b]));

        let holder = reach(vec![a], vec![b], true);
        assert_eq!(holder.manageable, BTreeSet::from([a, b]));
        assert!(must_manage(&holder, a).is_ok() && must_manage(&holder, c).is_err());
        assert!(must_manage_any(&holder).is_ok());
    }

    #[test]
    fn places_are_named_sorted_and_filtered() {
        let stations = HashMap::from([
            (
                60003760,
                "Jita IV - Moon 4 - Caldari Navy Assembly Plant".to_string(),
            ),
            (
                60000001,
                "Perimeter II - Moon 1 - Spacelane Patrol".to_string(),
            ),
        ]);
        let structures = HashMap::from([
            (
                1_035_466_617_946,
                "Jita - Tranquility Trading Tower".to_string(),
            ),
            (1_000_000_000_001, "Perimeter structure".to_string()),
        ]);
        let found = places_from("JITA", stations, structures);
        assert_eq!(
            found,
            vec![
                Place {
                    id: 1_035_466_617_946,
                    name: "Jita - Tranquility Trading Tower".into(),
                    kind: "structure"
                },
                Place {
                    id: 60003760,
                    name: "Jita IV - Moon 4 - Caldari Navy Assembly Plant".into(),
                    kind: "station"
                },
            ]
        );
    }

    #[test]
    fn programs_are_checked() {
        let p = |rate, hours| ProgramInput {
            name: "Corp buyback".into(),
            receiver_character_id: 1,
            location: "Jita 4-4".into(),
            rate_percent: rate,
            quote_hours: hours,
            enabled: true,
        };
        assert!(check_program(&p(90, 24)).is_ok());
        assert!(check_program(&p(0, 24)).is_err());
        assert!(check_program(&p(101, 24)).is_err());
        assert!(check_program(&p(90, 0)).is_err());
        assert!(check_program(&p(90, 169)).is_err());
    }
}
