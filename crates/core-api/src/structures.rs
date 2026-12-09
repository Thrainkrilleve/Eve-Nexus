// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Corporation structures (migration 0034, docs/design/structures.md).
//!
//! - **Connecting:** a leader of a corporation page clicks "Connect structures": the usual EVE
//!   sign-in with `SCOPES` added, for a character of theirs in that corporation with the
//!   Station Manager or Director role (or the CEO). At the callback, `connect` checks the same
//!   things as the corporation wallet and makes the character the corporation's source.
//! - **Reading** (`sweep`, queue `esi.structures.sweep`): hourly, the corporation's Upwell
//!   structures (fuel, state, timers, services). Every 10 minutes, the source character's EVE
//!   notifications; the structure kinds in `KINDS` are kept 90 days, the rest are not stored
//!   here.
//! - **Alerts:** new structure notifications, and fuel running under 7 days, 3 days and 1 day,
//!   go to the corporation's Discord webhook if one is set. Anything older than six hours is
//!   not sent, so connecting or adding a webhook doesn't replay history.
//! - **Viewing** (`GET /api/v1/leadership/units/{id}/structures`): leaders of the unit or a unit
//!   above it, as on Corp Wallets; everyone else gets 404.
//! - **Disconnecting** (`DELETE` on the same path) stops reading and deletes what was stored.
//!   Connecting, disconnecting and webhook changes are written to the audit log.

use crate::{
    AppState,
    account::names_for,
    admin::{AdminError, audit, bad, db_error, not_found},
    client_ip::ClientIp,
    org, pilot,
    reporter::alerts::{escape_alert, post_as, valid_webhook},
    session::{self, CurrentAccount},
    tokens::{self, RefreshError},
};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post, put},
};
use chrono::{DateTime, Duration, Utc};
use esi_engine::{client::EsiError, worker};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    net::IpAddr,
    sync::LazyLock,
};
use uuid::Uuid;

pub const STRUCTURES_SCOPE: &str = "esi-corporations.read_structures.v1";
pub const NOTIFICATIONS_SCOPE: &str = "esi-characters.read_notifications.v1";
/// What "Connect structures" asks CCP for, on top of the sign-in scopes.
pub const SCOPES: [&str; 2] = [STRUCTURES_SCOPE, NOTIFICATIONS_SCOPE];
pub const SWEEP_QUEUE: &str = "esi.structures.sweep";
/// ESI caches corporation structures for an hour and notifications for 10 minutes.
const STRUCTURES_EVERY_SECS: f64 = 3_600.0;
const NOTIFY_EVERY_SECS: f64 = 600.0;
const PER_SWEEP: i64 = 20;
const KEEP_DAYS: i32 = 90;
/// Older notifications and fuel states are shown on the page but not sent to Discord.
const SEND_WITHIN_HOURS: i64 = 6;
/// Fuel warnings, in hours left, from the first to the last.
const FUEL_STEPS: [i16; 3] = [168, 72, 24];
const WEBHOOK_NAME: &str = "Sovrel structures";
const RED: u32 = 0xDC3545;
const AMBER: u32 = 0xFFC107;
const BLUE: u32 = 0x0DCAF0;

fn webhook_aad(corp: i64) -> Vec<u8> {
    format!("sovrel:structures:webhook:{corp}").into_bytes()
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/leadership/units/{id}/structures",
            get(view).delete(disconnect),
        )
        .route(
            "/leadership/units/{id}/structures/webhook",
            put(set_webhook),
        )
        .route(
            "/leadership/units/{id}/structures/webhook/test",
            post(test_webhook),
        )
}

// ---------------------------------------------------------------------------
// Notification kinds
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Severity {
    Attack,
    Warning,
    Info,
}

/// The notification kinds kept, with what Discord and the page call them.
const KINDS: &[(&str, Severity, &str)] = &[
    ("StructureUnderAttack", Severity::Attack, "Under attack"),
    (
        "StructureLostShields",
        Severity::Attack,
        "Shields down, armor timer started",
    ),
    (
        "StructureLostArmor",
        Severity::Attack,
        "Armor down, hull timer started",
    ),
    ("StructureDestroyed", Severity::Attack, "Destroyed"),
    (
        "StructureWentLowPower",
        Severity::Warning,
        "Out of fuel: low power",
    ),
    (
        "StructureWentHighPower",
        Severity::Info,
        "Back to high power",
    ),
    ("StructureFuelAlert", Severity::Warning, "Fuel low"),
    (
        "StructureServicesOffline",
        Severity::Warning,
        "Services offline",
    ),
    (
        "StructureLowReagentsAlert",
        Severity::Warning,
        "Reagents low",
    ),
    (
        "StructureNoReagentsAlert",
        Severity::Warning,
        "Out of reagents",
    ),
    ("StructureAnchoring", Severity::Info, "Anchoring"),
    ("StructureUnanchoring", Severity::Warning, "Unanchoring"),
    ("StructureOnline", Severity::Info, "Online"),
    (
        "StructureImpendingAbandonmentAssetsAtRisk",
        Severity::Warning,
        "About to be abandoned",
    ),
    (
        "SkyhookUnderAttack",
        Severity::Attack,
        "Skyhook under attack",
    ),
    (
        "SkyhookLostShields",
        Severity::Attack,
        "Skyhook shields down",
    ),
    ("SkyhookDestroyed", Severity::Attack, "Skyhook destroyed"),
    ("SkyhookOnline", Severity::Info, "Skyhook online"),
    ("SkyhookDeployed", Severity::Info, "Skyhook deployed"),
    (
        "SovStructureReinforced",
        Severity::Attack,
        "Sovereignty structure reinforced",
    ),
    (
        "SovStructureDestroyed",
        Severity::Attack,
        "Sovereignty structure destroyed",
    ),
    (
        "EntosisCaptureStarted",
        Severity::Attack,
        "Entosis capture started",
    ),
    (
        "SovCommandNodeEventStarted",
        Severity::Attack,
        "Command nodes spawned",
    ),
    (
        "MercenaryDenAttacked",
        Severity::Attack,
        "Mercenary den under attack",
    ),
    (
        "MercenaryDenReinforced",
        Severity::Attack,
        "Mercenary den reinforced",
    ),
    (
        "OrbitalAttacked",
        Severity::Attack,
        "Customs office under attack",
    ),
    (
        "OrbitalReinforced",
        Severity::Attack,
        "Customs office reinforced",
    ),
    (
        "TowerAlertMsg",
        Severity::Attack,
        "Control tower under attack",
    ),
    (
        "TowerResourceAlertMsg",
        Severity::Warning,
        "Control tower fuel low",
    ),
];

fn kind(name: &str) -> Option<(Severity, &'static str)> {
    KINDS
        .iter()
        .find(|(k, _, _)| *k == name)
        .map(|(_, s, label)| (*s, *label))
}

/// What a notification says, read from its YAML text with a few patterns (no YAML parser:
/// the fields wanted are flat, and an unknown layout just leaves them empty).
#[derive(Debug, Default, PartialEq)]
struct Parsed {
    structure_id: Option<i64>,
    system_id: Option<i32>,
    type_id: Option<i32>,
    timer_ends: Option<DateTime<Utc>>,
    details: Value,
}

fn field<'t>(text: &'t str, re: &Regex) -> Option<&'t str> {
    re.captures(text).and_then(|c| c.get(1)).map(|m| m.as_str())
}

static STRUCTURE_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*structureID:\s*(?:&\w+\s+)?(\d+)").unwrap());
static SYSTEM_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?mi)^\s*solarsystemid:\s*(?:&\w+\s+)?(\d+)").unwrap());
static TYPE_ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\s*(?:structureTypeID|typeID):\s*(?:&\w+\s+)?(\d+)").unwrap()
});
static TIME_LEFT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*timeLeft:\s*(\d+)").unwrap());
static DECLOAK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*decloakTime:\s*(\d+)").unwrap());
/// Customs offices: when the reinforcement ends, as a Windows FILETIME.
static REINFORCE_EXIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*reinforceExitTime:\s*(\d+)").unwrap());
static TEXT_FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\s*(corpName|allianceName|charID|shieldPercentage|armorPercentage|hullPercentage|campaignEventType):\s*(.+?)\s*$").unwrap()
});

/// Windows FILETIME (100 ns since 1601) to a time.
fn filetime(v: i64) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp(v / 10_000_000 - 11_644_473_600, 0)
}

fn parse(text: &str, at: DateTime<Utc>) -> Parsed {
    let mut details = serde_json::Map::new();
    for c in TEXT_FIELD.captures_iter(text) {
        let value = c[2].trim_matches(|ch| ch == '\'' || ch == '"').to_string();
        // Names are other players' text: kept short, escaped where they're shown.
        details.insert(
            c[1].to_string(),
            json!(value.chars().take(100).collect::<String>()),
        );
    }
    let timer_ends = field(text, &TIME_LEFT)
        .and_then(|v| v.parse::<i64>().ok())
        .map(|ticks| at + Duration::seconds(ticks / 10_000_000))
        .or_else(|| {
            field(text, &DECLOAK)
                .or_else(|| field(text, &REINFORCE_EXIT))
                .and_then(|v| v.parse::<i64>().ok())
                .and_then(filetime)
        });
    Parsed {
        structure_id: field(text, &STRUCTURE_ID).and_then(|v| v.parse().ok()),
        system_id: field(text, &SYSTEM_ID).and_then(|v| v.parse().ok()),
        type_id: field(text, &TYPE_ID).and_then(|v| v.parse().ok()),
        timer_ends,
        details: Value::Object(details),
    }
}

// ---------------------------------------------------------------------------
// Connecting (called from the SSO callback)
// ---------------------------------------------------------------------------

/// Whether one of the account's characters reads a corporation's structures, so signing in
/// again keeps asking for the scopes.
pub async fn account_has_source(db: &sqlx::PgPool, account: Uuid) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM structure_sources s
                        JOIN characters c ON c.character_id = s.character_id
                        WHERE c.account_id = $1)",
    )
    .bind(account)
    .fetch_one(db)
    .await
}

/// Makes `character_id` the structures source of the corporation page `unit`. The error is a
/// short code for the page (`?structures_error=`).
pub async fn connect(
    state: &AppState,
    account: Uuid,
    unit: Uuid,
    character_id: i64,
    granted: &[String],
    ip: Option<IpAddr>,
) -> Result<(), &'static str> {
    let db = &state.db;
    let fail = |e: sqlx::Error| {
        tracing::error!(error = %e, "Could not connect corporation structures");
        "failed"
    };
    let unit_row: Option<(String, Option<i64>)> =
        sqlx::query_as("SELECT kind, eve_id FROM org_units WHERE id = $1")
            .bind(unit)
            .fetch_optional(db)
            .await
            .map_err(fail)?;
    let Some((_, Some(corp))) = unit_row.filter(|(k, _)| k == "corporation") else {
        return Err("not_corp");
    };
    let is_superadmin: bool =
        sqlx::query_scalar("SELECT is_superadmin FROM accounts WHERE id = $1")
            .bind(account)
            .fetch_one(db)
            .await
            .map_err(fail)?;
    if !org::can_lead(db, account, is_superadmin, unit)
        .await
        .map_err(fail)?
    {
        return Err("not_leader");
    }
    let in_corp: Option<i64> =
        sqlx::query_scalar("SELECT corporation_id FROM characters WHERE character_id = $1")
            .bind(character_id)
            .fetch_optional(db)
            .await
            .map_err(fail)?;
    if in_corp != Some(corp) {
        return Err("wrong_corp");
    }
    if !granted.iter().any(|s| s == STRUCTURES_SCOPE) {
        return Err("not_granted");
    }
    let roles: Option<Vec<String>> = sqlx::query_scalar(
        "SELECT roles FROM character_corp_roles
         WHERE character_id = $1 AND corporation_id = $2
           AND synced_at > NOW() - INTERVAL '26 hours'",
    )
    .bind(character_id)
    .bind(corp)
    .fetch_optional(db)
    .await
    .map_err(fail)?;
    let manages = roles
        .iter()
        .flatten()
        .any(|r| r == "Director" || r == "Station_Manager");
    let is_ceo: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM eve_corporation_info WHERE corporation_id = $1 AND ceo_id = $2)",
    )
    .bind(corp)
    .bind(character_id)
    .fetch_one(db)
    .await
    .map_err(fail)?;
    if !manages && !is_ceo {
        return Err("not_role");
    }

    let mut tx = db.begin().await.map_err(fail)?;
    sqlx::query(
        "INSERT INTO structure_sources (corporation_id, character_id, connected_by)
         VALUES ($1, $2, $3)
         ON CONFLICT (corporation_id) DO UPDATE SET character_id = EXCLUDED.character_id,
             connected_by = EXCLUDED.connected_by, connected_at = NOW(), fetched_at = NULL,
             last_error = NULL, error_at = NULL, notified_at = NULL, notify_error = NULL,
             notify_error_at = NULL",
    )
    .bind(corp)
    .bind(character_id)
    .bind(account)
    .execute(&mut *tx)
    .await
    .map_err(fail)?;
    audit(
        &mut tx,
        account,
        ip,
        "structures.connected",
        "org_unit",
        unit,
        json!({
            "corporation_id": corp,
            "character_id": character_id,
            "notifications": granted.iter().any(|s| s == NOTIFICATIONS_SCOPE),
        }),
    )
    .await
    .map_err(|_| "failed")?;
    tx.commit().await.map_err(fail)?;
    if let Err(e) = worker::enqueue_unless_waiting(db, SWEEP_QUEUE, "standard", 3).await {
        tracing::warn!(error = %e, "Could not queue the structures read");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct SweepReport {
    pub read: usize,
    pub failed: usize,
    pub events: usize,
    pub posted: usize,
}

#[derive(Deserialize)]
struct EsiStructure {
    structure_id: i64,
    type_id: i32,
    name: Option<String>,
    system_id: i32,
    state: String,
    fuel_expires: Option<DateTime<Utc>>,
    state_timer_start: Option<DateTime<Utc>>,
    state_timer_end: Option<DateTime<Utc>>,
    unanchors_at: Option<DateTime<Utc>>,
    reinforce_hour: Option<i16>,
    next_reinforce_hour: Option<i16>,
    next_reinforce_apply: Option<DateTime<Utc>>,
    #[serde(default)]
    services: Vec<Value>,
}

#[derive(Deserialize)]
struct EsiNotification {
    notification_id: i64,
    #[serde(rename = "type")]
    kind: String,
    timestamp: DateTime<Utc>,
    #[serde(default)]
    text: String,
}

#[derive(sqlx::FromRow)]
struct Due {
    corporation_id: i64,
    character_id: i64,
    character_name: String,
    in_corp: i64,
    structures_due: bool,
    notify_due: bool,
    has_structures: bool,
    has_notifications: bool,
}

pub async fn sweep(state: &AppState) -> Result<SweepReport, String> {
    let db = &state.db;
    sqlx::query("DELETE FROM structure_events WHERE timestamp < NOW() - make_interval(days => $1)")
        .bind(KEEP_DAYS)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    let mut report = SweepReport::default();

    let due: Vec<Due> = sqlx::query_as(
        "SELECT s.corporation_id, s.character_id, c.character_name, c.corporation_id AS in_corp,
                (GREATEST(s.fetched_at, s.error_at) IS NULL
                 OR GREATEST(s.fetched_at, s.error_at) < NOW() - make_interval(secs => $3))
                    AS structures_due,
                (GREATEST(s.notified_at, s.notify_error_at) IS NULL
                 OR GREATEST(s.notified_at, s.notify_error_at) < NOW() - make_interval(secs => $4))
                    AS notify_due,
                COALESCE(t.status IN ('valid', 'missing_scopes') AND $1 = ANY(t.granted_scopes),
                         FALSE) AS has_structures,
                COALESCE(t.status IN ('valid', 'missing_scopes') AND $2 = ANY(t.granted_scopes),
                         FALSE) AS has_notifications
         FROM structure_sources s
         JOIN characters c ON c.character_id = s.character_id
         LEFT JOIN esi_tokens t ON t.character_id = s.character_id
         ORDER BY LEAST(GREATEST(s.fetched_at, s.error_at), GREATEST(s.notified_at, s.notify_error_at))
                  NULLS FIRST
         LIMIT $5",
    )
    .bind(STRUCTURES_SCOPE)
    .bind(NOTIFICATIONS_SCOPE)
    .bind(STRUCTURES_EVERY_SECS)
    .bind(NOTIFY_EVERY_SECS)
    .bind(PER_SWEEP)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;

    for d in due.iter().filter(|d| d.structures_due || d.notify_due) {
        if state.esi_limiter.error_budget_low().await {
            return Err("ESI error budget is low".into());
        }
        let token = match usable_token(state, d).await {
            Ok(t) => Some(t),
            Err(e) => {
                let e = Some(e);
                record(
                    db,
                    d,
                    d.structures_due.then_some(&e),
                    d.notify_due.then_some(&e),
                )
                .await?;
                report.failed += 1;
                None
            }
        };
        let Some(token) = token else { continue };
        if d.structures_due {
            let result = if d.has_structures {
                read_structures(state, d, &token).await
            } else {
                Err(format!(
                    "{}'s EVE login no longer allows reading structures. Connect again.",
                    d.character_name
                ))
            };
            match &result {
                Ok(()) => report.read += 1,
                Err(e) => {
                    report.failed += 1;
                    tracing::info!(corporation_id = d.corporation_id, error = %e, "Structures not read");
                }
            }
            record(db, d, Some(&result.err()), None).await?;
        }
        if d.notify_due {
            let result = if d.has_notifications {
                read_notifications(state, d, &token).await
            } else {
                Err(format!(
                    "{} doesn't share EVE notifications, so attacks aren't seen. Connect again, or switch Notifications back on for that character under Characters.",
                    d.character_name
                ))
            };
            if let Ok(n) = &result {
                report.events += n;
            }
            record(db, d, None, Some(&result.err())).await?;
        }
    }

    report.posted += fuel_alerts(state).await?;
    report.posted += post_events(state).await?;
    Ok(report)
}

/// Saves the outcome of a read. `Some(None)`: that read worked; `Some(Some(e))`: it failed.
async fn record(
    db: &sqlx::PgPool,
    d: &Due,
    structures: Option<&Option<String>>,
    notifications: Option<&Option<String>>,
) -> Result<(), String> {
    if let Some(err) = structures {
        sqlx::query(
            "UPDATE structure_sources
             SET fetched_at = CASE WHEN $2::text IS NULL THEN NOW() ELSE fetched_at END,
                 last_error = $2, error_at = CASE WHEN $2::text IS NULL THEN NULL ELSE NOW() END
             WHERE corporation_id = $1",
        )
        .bind(d.corporation_id)
        .bind(err.as_deref())
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    }
    if let Some(err) = notifications {
        sqlx::query(
            "UPDATE structure_sources
             SET notified_at = CASE WHEN $2::text IS NULL THEN NOW() ELSE notified_at END,
                 notify_error = $2,
                 notify_error_at = CASE WHEN $2::text IS NULL THEN NULL ELSE NOW() END
             WHERE corporation_id = $1",
        )
        .bind(d.corporation_id)
        .bind(err.as_deref())
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

async fn usable_token(state: &AppState, d: &Due) -> Result<zeroize::Zeroizing<String>, String> {
    let who = &d.character_name;
    if d.in_corp != d.corporation_id {
        return Err(format!(
            "{who} is no longer in this corporation. Connect structures again with someone who is."
        ));
    }
    match tokens::access_token(state, d.character_id).await {
        Ok(t) => Ok(t.token),
        Err(RefreshError::Transient(e)) => Err(format!("Could not reach EVE: {e}")),
        Err(_) => Err(format!(
            "{who}'s EVE login stopped working. Connect structures again."
        )),
    }
}

async fn read_structures(state: &AppState, d: &Due, token: &str) -> Result<(), String> {
    let who = &d.character_name;
    let cid = d.corporation_id;
    let list: Vec<EsiStructure> =
        pilot::get_pages(state, &format!("/corporations/{cid}/structures"), token)
            .await
            .map_err(|e| match e {
                EsiError::TokenInvalid | EsiError::ApiStatus(403, _) => format!(
                    "EVE refused: {who} needs the Station Manager or Director role in game."
                ),
                other => pilot::describe(&other),
            })?;
    store_structures(&state.db, cid, &list)
        .await
        .map_err(|e| format!("Could not save the structures: {e}"))
}

async fn store_structures(
    db: &sqlx::PgPool,
    corp: i64,
    list: &[EsiStructure],
) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    let ids: Vec<i64> = list.iter().map(|s| s.structure_id).collect();
    sqlx::query(
        "DELETE FROM corp_structures WHERE corporation_id = $1 AND NOT (structure_id = ANY($2))",
    )
    .bind(corp)
    .bind(&ids)
    .execute(&mut *tx)
    .await?;
    for s in list {
        sqlx::query(
            "INSERT INTO corp_structures (structure_id, corporation_id, type_id, name, system_id,
                 state, fuel_expires, state_timer_start, state_timer_end, unanchors_at,
                 reinforce_hour, next_reinforce_hour, next_reinforce_apply, services, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, NOW())
             ON CONFLICT (structure_id) DO UPDATE SET corporation_id = EXCLUDED.corporation_id,
                 type_id = EXCLUDED.type_id, name = EXCLUDED.name, system_id = EXCLUDED.system_id,
                 state = EXCLUDED.state, fuel_expires = EXCLUDED.fuel_expires,
                 state_timer_start = EXCLUDED.state_timer_start,
                 state_timer_end = EXCLUDED.state_timer_end, unanchors_at = EXCLUDED.unanchors_at,
                 reinforce_hour = EXCLUDED.reinforce_hour,
                 next_reinforce_hour = EXCLUDED.next_reinforce_hour,
                 next_reinforce_apply = EXCLUDED.next_reinforce_apply,
                 services = EXCLUDED.services, updated_at = NOW(),
                 -- Refuelled past the first warning: warn again next time it runs low.
                 fuel_alerted_hours = CASE
                     WHEN EXCLUDED.fuel_expires IS NULL
                       OR EXCLUDED.fuel_expires > NOW() + make_interval(hours => $15)
                     THEN NULL ELSE corp_structures.fuel_alerted_hours END",
        )
        .bind(s.structure_id)
        .bind(corp)
        .bind(s.type_id)
        .bind(s.name.as_deref())
        .bind(s.system_id)
        .bind(&s.state)
        .bind(s.fuel_expires)
        .bind(s.state_timer_start)
        .bind(s.state_timer_end)
        .bind(s.unanchors_at)
        .bind(s.reinforce_hour)
        .bind(s.next_reinforce_hour)
        .bind(s.next_reinforce_apply)
        .bind(Value::Array(s.services.clone()))
        .bind(i32::from(FUEL_STEPS[0]))
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

/// Reads the character's notifications and keeps the structure ones. Returns how many were new.
async fn read_notifications(state: &AppState, d: &Due, token: &str) -> Result<usize, String> {
    let list: Vec<EsiNotification> = pilot::esi_get(
        state,
        &format!("/characters/{}/notifications", d.character_id),
        Some(token),
    )
    .await
    .map_err(|e| pilot::describe(&e))?;
    let mut new = 0;
    for n in list {
        if kind(&n.kind).is_none() {
            continue;
        }
        let p = parse(&n.text, n.timestamp);
        // Too old to send: stored as already handled, so it shows on the page only.
        let stale = n.timestamp < Utc::now() - Duration::hours(SEND_WITHIN_HOURS);
        let inserted = sqlx::query(
            "INSERT INTO structure_events (corporation_id, notification_id, kind, timestamp,
                 structure_id, system_id, type_id, timer_ends, details, posted_at, post_error)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9,
                     CASE WHEN $10 THEN NOW() END, CASE WHEN $10 THEN 'older than 6 hours' END)
             ON CONFLICT DO NOTHING",
        )
        .bind(d.corporation_id)
        .bind(n.notification_id)
        .bind(&n.kind)
        .bind(n.timestamp)
        .bind(p.structure_id)
        .bind(p.system_id)
        .bind(p.type_id)
        .bind(p.timer_ends)
        .bind(&p.details)
        .bind(stale)
        .execute(&state.db)
        .await
        .map_err(|e| format!("Could not save notifications: {e}"))?
        .rows_affected();
        new += inserted as usize;
    }
    Ok(new)
}

// ---------------------------------------------------------------------------
// Alerts
// ---------------------------------------------------------------------------

/// The corporation's webhook, unsealed; re-sealed with the active vault key when it was on an
/// older one. `Ok(None)`: no webhook.
async fn webhook_of(state: &AppState, corp: i64) -> Result<Option<String>, String> {
    type Sealed = (Option<Vec<u8>>, Option<Vec<u8>>, Option<i16>);
    let row: Option<Sealed> = sqlx::query_as(
        "SELECT webhook_ciphertext, webhook_nonce, webhook_key_version
         FROM structure_sources WHERE corporation_id = $1",
    )
    .bind(corp)
    .fetch_optional(&state.db)
    .await
    .map_err(|e| e.to_string())?;
    let Some((Some(ct), Some(nonce), Some(version))) = row else {
        return Ok(None);
    };
    let url = state
        .vault
        .decrypt(version, &ct, &nonce, &webhook_aad(corp))
        .map_err(|e| format!("could not decrypt the webhook ({e})"))?;
    if let Ok(sealed) = state.vault.encrypt(&url, &webhook_aad(corp))
        && sealed.key_version != version
    {
        let _ = sqlx::query(
            "UPDATE structure_sources SET webhook_ciphertext = $2, webhook_nonce = $3,
                 webhook_key_version = $4 WHERE corporation_id = $1",
        )
        .bind(corp)
        .bind(sealed.ciphertext)
        .bind(sealed.nonce)
        .bind(sealed.key_version)
        .execute(&state.db)
        .await;
    }
    Ok(Some(url.to_string()))
}

fn discord_time(t: DateTime<Utc>) -> String {
    let s = t.timestamp();
    format!("<t:{s}:F> (<t:{s}:R>)")
}

/// Names for an alert: structure, system, type and corporation.
struct AlertNames {
    names: HashMap<i64, String>,
    types: HashMap<i32, String>,
    structures: HashMap<i64, String>,
}

async fn alert_names(
    state: &AppState,
    systems: impl IntoIterator<Item = i32>,
    types: impl IntoIterator<Item = i32>,
    structures: &[i64],
    corps: impl IntoIterator<Item = i64>,
) -> Result<AlertNames, String> {
    let ids: BTreeSet<i64> = systems.into_iter().map(i64::from).chain(corps).collect();
    let names = names_for(state, ids).await.map_err(|e| e.1)?;
    let types: Vec<i32> = types.into_iter().collect();
    let types = state
        .names
        .resolve_types(&types)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(id, t)| (id, t.name))
        .collect();
    let structures: HashMap<i64, String> = sqlx::query_as::<_, (i64, String)>(
        "SELECT structure_id, name FROM corp_structures
         WHERE structure_id = ANY($1) AND name IS NOT NULL",
    )
    .bind(structures)
    .fetch_all(&state.db)
    .await
    .map_err(|e| e.to_string())?
    .into_iter()
    .collect();
    Ok(AlertNames {
        names,
        types,
        structures,
    })
}

#[derive(sqlx::FromRow)]
struct EventRow {
    corporation_id: i64,
    notification_id: i64,
    kind: String,
    timestamp: DateTime<Utc>,
    structure_id: Option<i64>,
    system_id: Option<i32>,
    type_id: Option<i32>,
    timer_ends: Option<DateTime<Utc>>,
    details: Value,
}

fn event_embed(e: &EventRow, n: &AlertNames) -> Value {
    let (severity, label) = kind(&e.kind).unwrap_or((Severity::Info, "Structure notification"));
    let what = e
        .structure_id
        .and_then(|id| n.structures.get(&id).cloned())
        .or_else(|| e.type_id.and_then(|t| n.types.get(&t).cloned()))
        .unwrap_or_else(|| "A structure".into());
    let mut lines = Vec::new();
    if let Some(s) = e.system_id {
        let system = n
            .names
            .get(&i64::from(s))
            .cloned()
            .unwrap_or_else(|| s.to_string());
        lines.push(format!("**System:** {}", escape_alert(&system)));
    }
    if let Some(t) = e.type_id.and_then(|t| n.types.get(&t)) {
        lines.push(format!("**Type:** {}", escape_alert(t)));
    }
    let text = |k: &str| {
        e.details
            .get(k)
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
    };
    let attacker: Vec<String> = [text("corpName"), text("allianceName")]
        .into_iter()
        .flatten()
        .map(escape_alert)
        .collect();
    if !attacker.is_empty() {
        lines.push(format!("**By:** {}", attacker.join(" / ")));
    }
    let hp: Vec<String> = [
        ("Shield", "shieldPercentage"),
        ("Armor", "armorPercentage"),
        ("Hull", "hullPercentage"),
    ]
    .into_iter()
    .filter_map(|(name, k)| {
        text(k)
            .and_then(|v| v.parse::<f64>().ok())
            .map(|v| format!("{name} {:.0}%", v))
    })
    .collect();
    if !hp.is_empty() {
        lines.push(hp.join(" · "));
    }
    if let Some(t) = e.timer_ends {
        lines.push(format!("**Timer ends:** {}", discord_time(t)));
    }
    lines.push(format!("**When:** {}", discord_time(e.timestamp)));
    json!({
        "title": format!("{label}: {}", escape_alert(&what)),
        "description": lines.join("\n"),
        "color": match severity { Severity::Attack => RED, Severity::Warning => AMBER, Severity::Info => BLUE },
        "footer": { "text": n.names.get(&e.corporation_id).cloned().unwrap_or_default() },
    })
}

/// Sends structure notifications that haven't gone out yet, oldest first.
async fn post_events(state: &AppState) -> Result<usize, String> {
    let db = &state.db;
    // Never sent and now too old: mark them so they stop being picked up.
    sqlx::query(
        "UPDATE structure_events SET posted_at = NOW(), post_error = COALESCE(post_error, 'older than 6 hours')
         WHERE posted_at IS NULL AND timestamp < NOW() - make_interval(hours => $1)",
    )
    .bind(SEND_WITHIN_HOURS as i32)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    let rows: Vec<EventRow> = sqlx::query_as(
        "SELECT corporation_id, notification_id, kind, timestamp, structure_id, system_id, type_id,
                timer_ends, details
         FROM structure_events WHERE posted_at IS NULL ORDER BY timestamp LIMIT 25",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    if rows.is_empty() {
        return Ok(0);
    }
    let structures: Vec<i64> = rows.iter().filter_map(|r| r.structure_id).collect();
    let names = alert_names(
        state,
        rows.iter().filter_map(|r| r.system_id),
        rows.iter().filter_map(|r| r.type_id),
        &structures,
        rows.iter().map(|r| r.corporation_id),
    )
    .await?;
    let mut hooks: HashMap<i64, Result<Option<String>, String>> = HashMap::new();
    let mut sent = 0;
    for r in &rows {
        let hook = match hooks.get(&r.corporation_id) {
            Some(h) => h.clone(),
            None => {
                let h = webhook_of(state, r.corporation_id).await;
                hooks.insert(r.corporation_id, h.clone());
                h
            }
        };
        let outcome = match hook {
            Ok(Some(url)) => post_as(
                &url,
                json!({ "embeds": [event_embed(r, &names)] }),
                WEBHOOK_NAME,
            )
            .await
            .err(),
            Ok(None) => Some("no webhook".to_string()),
            Err(e) => Some(e),
        };
        if outcome.is_none() {
            sent += 1;
        }
        // A failed post is not retried: attack alerts that arrive late do more harm than good.
        sqlx::query(
            "UPDATE structure_events SET posted_at = NOW(), post_error = $3
             WHERE corporation_id = $1 AND notification_id = $2",
        )
        .bind(r.corporation_id)
        .bind(r.notification_id)
        .bind(outcome)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    Ok(sent)
}

#[derive(sqlx::FromRow)]
struct FuelRow {
    structure_id: i64,
    corporation_id: i64,
    type_id: i32,
    system_id: i32,
    fuel_expires: DateTime<Utc>,
    fuel_alerted_hours: Option<i16>,
}

/// The fuel warning a structure is due, if any: the lowest step it has fallen under that wasn't
/// sent yet.
fn fuel_step(hours_left: f64, alerted: Option<i16>) -> Option<i16> {
    let step = FUEL_STEPS
        .iter()
        .copied()
        .filter(|s| hours_left <= f64::from(*s))
        .min()?;
    match alerted {
        Some(a) if a <= step => None,
        _ => Some(step),
    }
}

/// Sends fuel warnings for corporations with a webhook.
async fn fuel_alerts(state: &AppState) -> Result<usize, String> {
    let db = &state.db;
    let rows: Vec<FuelRow> = sqlx::query_as(
        "SELECT st.structure_id, st.corporation_id, st.type_id, st.system_id, st.fuel_expires,
                st.fuel_alerted_hours
         FROM corp_structures st
         JOIN structure_sources s ON s.corporation_id = st.corporation_id
         WHERE s.webhook_ciphertext IS NOT NULL AND st.fuel_expires IS NOT NULL
           AND st.fuel_expires < NOW() + make_interval(hours => $1)
           AND (st.fuel_alerted_hours IS NULL OR st.fuel_alerted_hours > $2)",
    )
    .bind(i32::from(FUEL_STEPS[0]))
    .bind(FUEL_STEPS[FUEL_STEPS.len() - 1])
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    let now = Utc::now();
    let due: Vec<(&FuelRow, i16)> = rows
        .iter()
        .filter_map(|r| {
            let hours = (r.fuel_expires - now).num_minutes() as f64 / 60.0;
            fuel_step(hours, r.fuel_alerted_hours).map(|s| (r, s))
        })
        .collect();
    if due.is_empty() {
        return Ok(0);
    }
    let structures: Vec<i64> = due.iter().map(|(r, _)| r.structure_id).collect();
    let names = alert_names(
        state,
        due.iter().map(|(r, _)| r.system_id),
        due.iter().map(|(r, _)| r.type_id),
        &structures,
        due.iter().map(|(r, _)| r.corporation_id),
    )
    .await?;
    let mut sent = 0;
    for (r, step) in due {
        let what = names
            .structures
            .get(&r.structure_id)
            .or_else(|| names.types.get(&r.type_id))
            .cloned()
            .unwrap_or_else(|| "A structure".into());
        let system = names
            .names
            .get(&i64::from(r.system_id))
            .cloned()
            .unwrap_or_else(|| r.system_id.to_string());
        let payload = json!({ "embeds": [{
            "title": format!("Fuel low: {}", escape_alert(&what)),
            "description": format!(
                "**System:** {}\n**Fuel runs out:** {}",
                escape_alert(&system),
                discord_time(r.fuel_expires)
            ),
            "color": if step <= 24 { RED } else { AMBER },
            "footer": { "text": names.names.get(&r.corporation_id).cloned().unwrap_or_default() },
        }]});
        let result = match webhook_of(state, r.corporation_id).await {
            Ok(Some(url)) => post_as(&url, payload, WEBHOOK_NAME).await,
            Ok(None) => Ok(()),
            Err(e) => Err(e),
        };
        // Marked either way, so a broken webhook doesn't repeat the warning every five minutes.
        sqlx::query("UPDATE corp_structures SET fuel_alerted_hours = $2 WHERE structure_id = $1")
            .bind(r.structure_id)
            .bind(step)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
        match result {
            Ok(()) => sent += 1,
            Err(e) => {
                tracing::info!(corporation_id = r.corporation_id, error = %e, "Fuel warning not sent")
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    Ok(sent)
}

// ---------------------------------------------------------------------------
// GET /api/v1/leadership/units/{id}/structures
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct UnitInfo {
    id: Uuid,
    kind: String,
    name: String,
    eve_id: Option<i64>,
    parent_id: Option<Uuid>,
}

#[derive(Serialize, sqlx::FromRow)]
struct CorpRow {
    unit_id: Uuid,
    corporation_id: i64,
    name: String,
    character_id: Option<i64>,
    character_name: Option<String>,
    connected_at: Option<DateTime<Utc>>,
    fetched_at: Option<DateTime<Utc>>,
    last_error: Option<String>,
    notified_at: Option<DateTime<Utc>>,
    notify_error: Option<String>,
    webhook_set: bool,
}

#[derive(Serialize, sqlx::FromRow)]
struct StructureRow {
    structure_id: i64,
    corporation_id: i64,
    type_id: i32,
    name: Option<String>,
    system_id: i32,
    state: String,
    fuel_expires: Option<DateTime<Utc>>,
    state_timer_start: Option<DateTime<Utc>>,
    state_timer_end: Option<DateTime<Utc>>,
    unanchors_at: Option<DateTime<Utc>>,
    reinforce_hour: Option<i16>,
    services: Value,
    updated_at: DateTime<Utc>,
}

#[derive(Serialize)]
struct EventView {
    corporation_id: i64,
    notification_id: i64,
    kind: String,
    label: &'static str,
    severity: &'static str,
    timestamp: DateTime<Utc>,
    structure_id: Option<i64>,
    system_id: Option<i32>,
    type_id: Option<i32>,
    timer_ends: Option<DateTime<Utc>>,
    details: Value,
    posted_at: Option<DateTime<Utc>>,
    post_error: Option<String>,
}

#[derive(Serialize)]
struct StructuresView {
    unit: UnitInfo,
    corporations: Vec<CorpRow>,
    structures: Vec<StructureRow>,
    events: Vec<EventView>,
    names: HashMap<i64, String>,
    types: HashMap<i32, String>,
    /// For the connect form (it posts to /sso/start).
    policy_version: String,
}

/// The unit, if the viewer leads it or a unit above it; 404 otherwise.
async fn led_unit(
    state: &AppState,
    viewer: &CurrentAccount,
    id: Uuid,
) -> Result<UnitInfo, AdminError> {
    let unit: Option<UnitInfo> =
        sqlx::query_as("SELECT id, kind, name, eve_id, parent_id FROM org_units WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(db_error)?;
    match unit {
        Some(u)
            if org::can_lead(&state.db, viewer.account_id, viewer.is_superadmin, id)
                .await
                .map_err(db_error)? =>
        {
            Ok(u)
        }
        _ => Err(not_found("Page")),
    }
}

async fn view(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Path(id): Path<Uuid>,
) -> Result<Json<StructuresView>, AdminError> {
    let db = &state.db;
    let unit = led_unit(&state, &viewer, id).await?;
    let holdings = org::led_holdings(db, viewer.account_id, viewer.is_superadmin)
        .await
        .map_err(db_error)?;
    let corporations: Vec<CorpRow> = sqlx::query_as(
        "WITH RECURSIVE down AS (
             SELECT id, kind, eve_id, name, 0 AS depth FROM org_units WHERE id = $1
             UNION ALL
             SELECT u.id, u.kind, u.eve_id, u.name, down.depth + 1
             FROM org_units u JOIN down ON u.parent_id = down.id
             WHERE down.depth < 8
               -- Holding corps only from their own corporation's page, for their leaders.
               AND (NOT u.is_holding OR (down.depth = 0 AND u.id = ANY($2)))
         )
         SELECT d.id AS unit_id, d.eve_id AS corporation_id, d.name,
                s.character_id, c.character_name, s.connected_at, s.fetched_at, s.last_error,
                s.notified_at, s.notify_error, s.webhook_ciphertext IS NOT NULL AS webhook_set
         FROM down d
         LEFT JOIN structure_sources s ON s.corporation_id = d.eve_id
         LEFT JOIN characters c ON c.character_id = s.character_id
         WHERE d.kind = 'corporation' AND d.eve_id IS NOT NULL
         ORDER BY d.name",
    )
    .bind(id)
    .bind(&holdings)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let corps: Vec<i64> = corporations.iter().map(|c| c.corporation_id).collect();
    let structures: Vec<StructureRow> = sqlx::query_as(
        "SELECT structure_id, corporation_id, type_id, name, system_id, state, fuel_expires,
                state_timer_start, state_timer_end, unanchors_at, reinforce_hour, services,
                updated_at
         FROM corp_structures WHERE corporation_id = ANY($1)
         ORDER BY fuel_expires NULLS FIRST, name",
    )
    .bind(&corps)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let rows: Vec<(EventRow, Option<DateTime<Utc>>, Option<String>)> = sqlx::query_as::<
        _,
        (
            i64,
            i64,
            String,
            DateTime<Utc>,
            Option<i64>,
            Option<i32>,
            Option<i32>,
            Option<DateTime<Utc>>,
            Value,
            Option<DateTime<Utc>>,
            Option<String>,
        ),
    >(
        "SELECT corporation_id, notification_id, kind, timestamp, structure_id, system_id, type_id,
                timer_ends, details, posted_at, post_error
         FROM structure_events WHERE corporation_id = ANY($1)
         ORDER BY timestamp DESC LIMIT 100",
    )
    .bind(&corps)
    .fetch_all(db)
    .await
    .map_err(db_error)?
    .into_iter()
    .map(|r| {
        (
            EventRow {
                corporation_id: r.0,
                notification_id: r.1,
                kind: r.2,
                timestamp: r.3,
                structure_id: r.4,
                system_id: r.5,
                type_id: r.6,
                timer_ends: r.7,
                details: r.8,
            },
            r.9,
            r.10,
        )
    })
    .collect();
    let events: Vec<EventView> = rows
        .into_iter()
        .map(|(e, posted_at, post_error)| {
            let (severity, label) = kind(&e.kind).unwrap_or((Severity::Info, "Notification"));
            EventView {
                corporation_id: e.corporation_id,
                notification_id: e.notification_id,
                label,
                severity: match severity {
                    Severity::Attack => "attack",
                    Severity::Warning => "warning",
                    Severity::Info => "info",
                },
                kind: e.kind,
                timestamp: e.timestamp,
                structure_id: e.structure_id,
                system_id: e.system_id,
                type_id: e.type_id,
                timer_ends: e.timer_ends,
                details: e.details,
                posted_at,
                post_error,
            }
        })
        .collect();

    let ids: BTreeSet<i64> = structures
        .iter()
        .map(|s| i64::from(s.system_id))
        .chain(events.iter().filter_map(|e| e.system_id.map(i64::from)))
        .collect();
    let names = names_for(&state, ids).await?;
    let type_ids: Vec<i32> = structures
        .iter()
        .map(|s| s.type_id)
        .chain(events.iter().filter_map(|e| e.type_id))
        .collect();
    let types = state
        .names
        .resolve_types(&type_ids)
        .await
        .map_err(db_error)?
        .into_iter()
        .map(|(id, t)| (id, t.name))
        .collect();
    Ok(Json(StructuresView {
        unit,
        corporations,
        structures,
        events,
        names,
        types,
        policy_version: state.config.consent_policy_version.clone(),
    }))
}

// ---------------------------------------------------------------------------
// PUT /api/v1/leadership/units/{id}/structures/webhook  { url: string | null }
// POST .../webhook/test
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct WebhookInput {
    url: Option<String>,
}

/// The corporation a structures action is for: the unit must be a connected corporation.
async fn connected_corp(
    state: &AppState,
    viewer: &CurrentAccount,
    id: Uuid,
) -> Result<i64, AdminError> {
    let unit = led_unit(state, viewer, id).await?;
    let Some(corp) = unit.eve_id.filter(|_| unit.kind == "corporation") else {
        return Err(bad("Pick a corporation"));
    };
    let connected: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM structure_sources WHERE corporation_id = $1)",
    )
    .bind(corp)
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    if !connected {
        return Err(bad("Connect this corporation's structures first"));
    }
    Ok(corp)
}

async fn set_webhook(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<WebhookInput>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let corp = connected_corp(&state, &viewer, id).await?;
    let url = input
        .url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty());
    if let Some(u) = url
        && !valid_webhook(u)
    {
        return Err(bad(
            "That isn't a Discord webhook link. Copy it from the channel's Integrations → Webhooks.",
        ));
    }
    let sealed = match url {
        Some(u) => Some(
            state
                .vault
                .encrypt(u, &webhook_aad(corp))
                .map_err(|e| bad(format!("Could not store the webhook: {e}")))?,
        ),
        None => None,
    };
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query(
        "UPDATE structure_sources SET webhook_ciphertext = $2, webhook_nonce = $3,
             webhook_key_version = $4 WHERE corporation_id = $1",
    )
    .bind(corp)
    .bind(sealed.as_ref().map(|s| s.ciphertext.clone()))
    .bind(sealed.as_ref().map(|s| s.nonce.clone()))
    .bind(sealed.as_ref().map(|s| s.key_version))
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        if url.is_some() {
            "structures.webhook_set"
        } else {
            "structures.webhook_removed"
        },
        "org_unit",
        id,
        json!({
            "corporation_id": corp,
            "webhook": url.and_then(crate::reporter::webhook_id_suffix),
        }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn test_webhook(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let corp = connected_corp(&state, &viewer, id).await?;
    let Some(url) = webhook_of(&state, corp).await.map_err(|e| bad(&e))? else {
        return Err(bad("Set a webhook first"));
    };
    post_as(
        &url,
        json!({ "embeds": [{
            "title": "Sovrel structure alerts are on",
            "description": "Attacks, reinforcement timers and low fuel for this corporation's structures will be posted here.",
            "color": BLUE,
        }]}),
        WEBHOOK_NAME,
    )
    .await
    .map_err(|e| bad(format!("Discord didn't take the test message: {e}")))?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// DELETE /api/v1/leadership/units/{id}/structures: stop reading and forget it
// ---------------------------------------------------------------------------

async fn disconnect(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let unit = led_unit(&state, &viewer, id).await?;
    let Some(corp) = unit.eve_id.filter(|_| unit.kind == "corporation") else {
        return Err(bad("Only a corporation's structures can be disconnected"));
    };
    let mut tx = state.db.begin().await.map_err(db_error)?;
    // Structures and events go with the source (ON DELETE CASCADE).
    let character: Option<i64> = sqlx::query_scalar(
        "DELETE FROM structure_sources WHERE corporation_id = $1 RETURNING character_id",
    )
    .bind(corp)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "structures.disconnected",
        "org_unit",
        id,
        json!({ "corporation_id": corp, "character_id": character }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_attack_notification() {
        let text = "allianceID: 99000001\nallianceLinkData:\n- showinfo\n- 16159\n- 99000001\nallianceName: Example Alliance\narmorPercentage: 100.0\ncharID: 2112000001\ncorpLinkData:\n- showinfo\n- 2\n- 98000001\ncorpName: Example Corp\nhullPercentage: 100.0\nshieldPercentage: 42.75\nsolarsystemID: 30000142\nstructureID: &id001 1035000000001\nstructureShowInfoData:\n- showinfo\n- 35832\n- *id001\nstructureTypeID: 35832\n";
        let p = parse(text, Utc::now());
        assert_eq!(p.structure_id, Some(1_035_000_000_001));
        assert_eq!(p.system_id, Some(30_000_142));
        assert_eq!(p.type_id, Some(35_832));
        assert_eq!(p.details["corpName"], "Example Corp");
        assert_eq!(p.details["allianceName"], "Example Alliance");
        assert_eq!(p.details["shieldPercentage"], "42.75");
        assert!(p.timer_ends.is_none());
    }

    #[test]
    fn reads_a_reinforcement_timer() {
        let at = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        // One day in 100 ns ticks.
        let text = "solarsystemID: 30000142\nstructureID: &id001 1035000000001\ntimeLeft: 864000000000\nstructureTypeID: 35832\n";
        let p = parse(text, at);
        assert_eq!(p.timer_ends, Some(at + Duration::days(1)));
    }

    #[test]
    fn reads_a_sovereignty_decloak_time() {
        // 2027-01-01T00:00:00Z as a Windows FILETIME.
        let text =
            "campaignEventType: 2\ndecloakTime: 134432352000000000\nsolarSystemID: 30000142\n";
        let p = parse(text, Utc::now());
        assert_eq!(p.system_id, Some(30_000_142));
        assert_eq!(p.timer_ends, DateTime::from_timestamp(1_798_761_600, 0));
    }

    #[test]
    fn reads_a_customs_office_exit_time() {
        let text = "aggressorAllianceID: 99000002\nplanetID: 40009077\nreinforceExitTime: 134432352000000000\nsolarSystemID: 30000142\ntypeID: 2233\n";
        let p = parse(text, Utc::now());
        assert_eq!(p.type_id, Some(2_233));
        assert_eq!(p.timer_ends, DateTime::from_timestamp(1_798_761_600, 0));
    }

    #[test]
    fn fuel_warnings_step_down_once_each() {
        assert_eq!(fuel_step(200.0, None), None);
        assert_eq!(fuel_step(160.0, None), Some(168));
        assert_eq!(fuel_step(160.0, Some(168)), None);
        assert_eq!(fuel_step(70.0, Some(168)), Some(72));
        assert_eq!(fuel_step(10.0, Some(168)), Some(24));
        assert_eq!(fuel_step(10.0, Some(24)), None);
        assert_eq!(fuel_step(-5.0, None), Some(24));
    }

    #[test]
    fn known_kinds_only() {
        assert!(kind("StructureUnderAttack").is_some());
        assert!(kind("CorpAllBillMsg").is_none());
    }
}
