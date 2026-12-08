// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Timer board (migration 0035, docs/design/timers.md).
//!
//! - **Reach:** every timer is posted for one org unit. Members of that unit, and of every unit
//!   under it, see it; so do leaders of it or of a unit above it. Everyone else gets 404.
//! - **Who adds:** pilots holding `ops.timers.manage` add timers for their own units (their
//!   corporation, alliance or coalition); leaders add them for the units they lead and
//!   everything below. The same rule edits and deletes, and moving a timer needs it on both
//!   units.
//! - **Our structures:** the sweep (`ops.timers.sweep`, every 5 minutes) adds a timer for each
//!   connected structure that is reinforced, anchoring or unanchoring, posted for the owning
//!   corporation's alliance (or the corporation, if it has none). A repair or a changed timer
//!   removes or replaces it. These can be moved and given notes, not deleted.
//! - **Reminders:** an hour before a timer comes out, it is posted to the Discord webhook of its
//!   unit, if one is set. Leaders of a unit set its webhook. Only the timer's own unit gets it,
//!   so a channel never sees timers posted for a narrower reach.
//! - Past timers stay on the board for 48 hours and are deleted after 30 days. Adding, changing
//!   and deleting timers, and webhook changes, are written to the audit log.

use crate::{
    AppState,
    admin::{AdminError, audit, bad, db_error, not_found},
    client_ip::ClientIp,
    org,
    reporter::alerts::{escape_alert, post_as, valid_webhook},
    session::{self, CurrentAccount},
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post, put},
};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use uuid::Uuid;

pub const SWEEP_QUEUE: &str = "ops.timers.sweep";
pub const MANAGE: &str = "ops.timers.manage";

/// The reminder goes out once a timer is this close.
const REMIND_WITHIN_MINUTES: i64 = 60;
/// Past timers stay on the board this long.
const SHOW_PAST_HOURS: i64 = 48;
/// Past timers are deleted after this many days.
const KEEP_DAYS: i32 = 30;
/// How far ahead a timer may be set. Structure timers are never more than about a week out.
const MAX_AHEAD_DAYS: i64 = 30;
const MAX_TEXT: usize = 100;
const MAX_NOTES: usize = 1000;
const WEBHOOK_NAME: &str = "Sovrel timers";

const KINDS: &[(&str, &str)] = &[
    ("armor", "Armor"),
    ("hull", "Hull"),
    ("anchoring", "Anchoring"),
    ("unanchoring", "Unanchoring"),
    ("sov", "Sovereignty"),
    ("moon", "Moon extraction"),
    ("other", "Other"),
];
const SIDES: &[(&str, &str, u32)] = &[
    ("friendly", "Ours: defend", 0xFFC107),
    ("hostile", "Theirs: attack", 0xDC3545),
    ("third_party", "Third party", 0x0DCAF0),
];

fn kind_label(kind: &str) -> &'static str {
    KINDS
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or("Timer", |(_, l)| l)
}

fn side_of(side: &str) -> (&'static str, u32) {
    SIDES
        .iter()
        .find(|(s, _, _)| *s == side)
        .map_or(("", 0x0DCAF0), |(_, l, c)| (*l, *c))
}

fn webhook_aad(unit: Uuid) -> Vec<u8> {
    format!("sovrel:timers:webhook:{unit}").into_bytes()
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/timers", get(board).post(create))
        .route("/timers/systems", get(systems))
        .route("/timers/{id}", put(update).delete(remove))
        .route("/timers/webhooks/{unit}", put(set_webhook))
        .route("/timers/webhooks/{unit}/test", post(test_webhook))
}

// ---------------------------------------------------------------------------
// Who sees and who posts
// ---------------------------------------------------------------------------

struct Reach {
    /// Units whose timers the viewer sees.
    visible: Vec<Uuid>,
    /// Units the viewer may post, change and delete timers for.
    postable: Vec<Uuid>,
    /// Units the viewer leads (sets their webhook).
    led: Vec<Uuid>,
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

fn reach(members: Vec<Uuid>, led: Vec<Uuid>, manages: bool) -> Reach {
    let visible: BTreeSet<Uuid> = members.iter().chain(&led).copied().collect();
    let postable: BTreeSet<Uuid> = led
        .iter()
        .chain(if manages { members.iter() } else { [].iter() })
        .copied()
        .collect();
    Reach {
        visible: visible.into_iter().collect(),
        postable: postable.into_iter().collect(),
        led,
    }
}

// ---------------------------------------------------------------------------
// GET /api/v1/timers
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct TimerRow {
    id: Uuid,
    unit_id: Uuid,
    unit_name: String,
    unit_kind: String,
    kind: String,
    side: String,
    system_id: i32,
    system_name: Option<String>,
    region_name: Option<String>,
    security: Option<f32>,
    structure_type: Option<String>,
    structure_name: Option<String>,
    owner: Option<String>,
    notes: String,
    ends_at: DateTime<Utc>,
    source: String,
    created_by_name: Option<String>,
    created_at: DateTime<Utc>,
    reminded_at: Option<DateTime<Utc>>,
    remind_error: Option<String>,
    #[sqlx(skip)]
    can_edit: bool,
}

#[derive(Serialize, sqlx::FromRow)]
struct UnitRow {
    id: Uuid,
    kind: String,
    name: String,
    parent_id: Option<Uuid>,
    webhook_set: bool,
    #[sqlx(skip)]
    can_post: bool,
    #[sqlx(skip)]
    leads: bool,
}

#[derive(Serialize)]
struct BoardView {
    timers: Vec<TimerRow>,
    /// Units the viewer may post for or leads, for the form and the webhook settings.
    units: Vec<UnitRow>,
    now: DateTime<Utc>,
}

/// The board's columns; a macro so the SQL stays one static string.
macro_rules! timer_select {
    () => {
        "SELECT t.id, t.unit_id, u.name AS unit_name, u.kind AS unit_kind,
        t.kind, t.side, t.system_id, s.name AS system_name, r.name AS region_name, s.security,
        t.structure_type, t.structure_name, t.owner, t.notes, t.ends_at, t.source,
        c.character_name AS created_by_name, t.created_at, t.reminded_at, t.remind_error
     FROM timers t
     JOIN org_units u ON u.id = t.unit_id
     LEFT JOIN sde_solar_systems s ON s.solar_system_id = t.system_id
     LEFT JOIN sde_regions r ON r.region_id = s.region_id
     LEFT JOIN characters c ON c.account_id = t.created_by AND c.is_main "
    };
}

async fn board(
    State(state): State<AppState>,
    viewer: CurrentAccount,
) -> Result<Json<BoardView>, AdminError> {
    let reach = reach_of(&state, &viewer).await?;
    let mut timers: Vec<TimerRow> = sqlx::query_as(concat!(
        timer_select!(),
        "         WHERE t.unit_id = ANY($1) AND t.ends_at > NOW() - make_interval(hours => $2)
         ORDER BY t.ends_at"
    ))
    .bind(&reach.visible)
    .bind(SHOW_PAST_HOURS as i32)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    for t in &mut timers {
        t.can_edit = reach.postable.contains(&t.unit_id);
    }
    let wanted: Vec<Uuid> = reach
        .postable
        .iter()
        .chain(&reach.led)
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut units: Vec<UnitRow> = sqlx::query_as(
        "SELECT u.id, u.kind, u.name, u.parent_id,
                EXISTS (SELECT 1 FROM timer_webhooks w WHERE w.unit_id = u.id) AS webhook_set
         FROM org_units u WHERE u.id = ANY($1)
         ORDER BY CASE u.kind WHEN 'coalition' THEN 0 WHEN 'alliance' THEN 1 ELSE 2 END, u.name",
    )
    .bind(&wanted)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    for u in &mut units {
        u.can_post = reach.postable.contains(&u.id);
        u.leads = reach.led.contains(&u.id);
    }
    Ok(Json(BoardView {
        timers,
        units,
        now: Utc::now(),
    }))
}

// ---------------------------------------------------------------------------
// GET /api/v1/timers/systems?q=: solar system names for the form
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct SystemQuery {
    q: String,
}

#[derive(Serialize, sqlx::FromRow)]
struct SystemHit {
    id: i32,
    name: String,
    region: Option<String>,
    security: f32,
}

async fn systems(
    State(state): State<AppState>,
    _viewer: CurrentAccount,
    Query(q): Query<SystemQuery>,
) -> Result<Json<Vec<SystemHit>>, AdminError> {
    let q = q.q.trim();
    if q.is_empty() || q.chars().count() > 40 {
        return Ok(Json(Vec::new()));
    }
    let like = format!(
        "%{}%",
        q.replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    );
    let hits = sqlx::query_as(
        "SELECT s.solar_system_id AS id, s.name, r.name AS region, s.security
         FROM sde_solar_systems s LEFT JOIN sde_regions r ON r.region_id = s.region_id
         WHERE s.name ILIKE $1
         ORDER BY lower(s.name) = lower($2) DESC, lower(s.name) LIKE lower($2) || '%' DESC, s.name
         LIMIT 12",
    )
    .bind(like)
    .bind(q)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(hits))
}

// ---------------------------------------------------------------------------
// POST /api/v1/timers, PUT and DELETE /api/v1/timers/{id}
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct TimerInput {
    unit_id: Uuid,
    kind: String,
    side: String,
    system_id: i32,
    structure_type: Option<String>,
    structure_name: Option<String>,
    owner: Option<String>,
    #[serde(default)]
    notes: String,
    ends_at: DateTime<Utc>,
}

/// Trimmed, empty as None, and no longer than `MAX_TEXT`.
fn short_text(v: Option<&str>, what: &str) -> Result<Option<String>, AdminError> {
    let v = v.map(str::trim).filter(|s| !s.is_empty());
    match v {
        Some(s) if s.chars().count() > MAX_TEXT => {
            Err(bad(format!("{what} can be at most {MAX_TEXT} characters")))
        }
        Some(s) if s.chars().any(char::is_control) => {
            Err(bad(format!("{what} can't contain control characters")))
        }
        other => Ok(other.map(str::to_string)),
    }
}

fn notes_text(v: &str) -> Result<String, AdminError> {
    let v = v.trim();
    if v.chars().count() > MAX_NOTES {
        return Err(bad(format!("Notes can be at most {MAX_NOTES} characters")));
    }
    if v.chars().any(|c| c.is_control() && c != '\n') {
        return Err(bad("Notes can't contain control characters"));
    }
    Ok(v.to_string())
}

struct Checked {
    structure_type: Option<String>,
    structure_name: Option<String>,
    owner: Option<String>,
    notes: String,
}

/// Checks a timer from the form. `now` is passed in so the time checks can be tested.
fn check(input: &TimerInput, now: DateTime<Utc>) -> Result<Checked, AdminError> {
    if !KINDS.iter().any(|(k, _)| *k == input.kind) {
        return Err(bad("Pick what kind of timer it is"));
    }
    if !SIDES.iter().any(|(s, _, _)| *s == input.side) {
        return Err(bad("Pick whose structure it is"));
    }
    if input.ends_at <= now {
        return Err(bad(
            "That time has already passed. Times are EVE time (UTC).",
        ));
    }
    if input.ends_at > now + Duration::days(MAX_AHEAD_DAYS) {
        return Err(bad(format!(
            "A timer can be at most {MAX_AHEAD_DAYS} days away"
        )));
    }
    Ok(Checked {
        structure_type: short_text(input.structure_type.as_deref(), "The structure type")?,
        structure_name: short_text(input.structure_name.as_deref(), "The structure name")?,
        owner: short_text(input.owner.as_deref(), "The owner")?,
        notes: notes_text(&input.notes)?,
    })
}

async fn system_exists(state: &AppState, id: i32) -> Result<bool, AdminError> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM sde_solar_systems WHERE solar_system_id = $1)")
        .bind(id)
        .fetch_one(&state.db)
        .await
        .map_err(db_error)
}

async fn create(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<TimerInput>,
) -> Result<(StatusCode, Json<Value>), AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    if !reach.postable.contains(&input.unit_id) {
        return Err(bad(
            "You can't post timers there. Leaders post for the pages they lead; pilots with timer rights post for their own corporation, alliance or coalition.",
        ));
    }
    let c = check(&input, Utc::now())?;
    if !system_exists(&state, input.system_id).await? {
        return Err(bad("Pick a solar system from the list"));
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO timers (unit_id, kind, side, system_id, structure_type, structure_name,
             owner, notes, ends_at, created_by, updated_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $10) RETURNING id",
    )
    .bind(input.unit_id)
    .bind(&input.kind)
    .bind(&input.side)
    .bind(input.system_id)
    .bind(&c.structure_type)
    .bind(&c.structure_name)
    .bind(&c.owner)
    .bind(&c.notes)
    .bind(input.ends_at)
    .bind(viewer.account_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "timers.created",
        "timer",
        id,
        json!({
            "unit_id": input.unit_id,
            "kind": input.kind,
            "side": input.side,
            "system_id": input.system_id,
            "ends_at": input.ends_at,
        }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

#[derive(sqlx::FromRow)]
struct Existing {
    unit_id: Uuid,
    source: String,
    ends_at: DateTime<Utc>,
}

/// The timer, if the viewer can see it; 404 otherwise. 403-style refusals for timers they can
/// see but not change come back as 400 with a reason.
async fn editable(state: &AppState, reach: &Reach, id: Uuid) -> Result<Existing, AdminError> {
    let row: Option<Existing> =
        sqlx::query_as("SELECT unit_id, source, ends_at FROM timers WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(db_error)?;
    let Some(t) = row.filter(|t| reach.visible.contains(&t.unit_id)) else {
        return Err(not_found("Timer"));
    };
    if !reach.postable.contains(&t.unit_id) {
        return Err(bad("You can see this timer but not change it"));
    }
    Ok(t)
}

async fn update(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<TimerInput>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    let old = editable(&state, &reach, id).await?;
    if !reach.postable.contains(&input.unit_id) {
        return Err(bad("You can't move a timer to that page"));
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    if old.source == "structures" {
        // Read from the structure list: only the reach and the notes are ours to change.
        let notes = notes_text(&input.notes)?;
        sqlx::query(
            "UPDATE timers SET unit_id = $2, notes = $3, updated_by = $4, updated_at = NOW()
             WHERE id = $1",
        )
        .bind(id)
        .bind(input.unit_id)
        .bind(&notes)
        .bind(viewer.account_id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    } else {
        let c = check(&input, Utc::now())?;
        if !system_exists(&state, input.system_id).await? {
            return Err(bad("Pick a solar system from the list"));
        }
        sqlx::query(
            "UPDATE timers SET unit_id = $2, kind = $3, side = $4, system_id = $5,
                 structure_type = $6, structure_name = $7, owner = $8, notes = $9, ends_at = $10,
                 updated_by = $11, updated_at = NOW(),
                 -- A new time gets a new reminder.
                 reminded_at = CASE WHEN ends_at = $10 THEN reminded_at END,
                 remind_error = CASE WHEN ends_at = $10 THEN remind_error END
             WHERE id = $1",
        )
        .bind(id)
        .bind(input.unit_id)
        .bind(&input.kind)
        .bind(&input.side)
        .bind(input.system_id)
        .bind(&c.structure_type)
        .bind(&c.structure_name)
        .bind(&c.owner)
        .bind(&c.notes)
        .bind(input.ends_at)
        .bind(viewer.account_id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    }
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "timers.updated",
        "timer",
        id,
        json!({
            "unit_id": input.unit_id,
            "moved_from": (old.unit_id != input.unit_id).then_some(old.unit_id),
            "ends_at": if old.source == "structures" { old.ends_at } else { input.ends_at },
        }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    let old = editable(&state, &reach, id).await?;
    if old.source == "structures" {
        return Err(bad(
            "This timer comes from the structure list. It goes away when the timer is over or the structure is repaired.",
        ));
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query("DELETE FROM timers WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "timers.deleted",
        "timer",
        id,
        json!({ "unit_id": old.unit_id, "ends_at": old.ends_at }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Webhooks: PUT /api/v1/timers/webhooks/{unit}, POST .../test
// ---------------------------------------------------------------------------

async fn led_unit(state: &AppState, viewer: &CurrentAccount, unit: Uuid) -> Result<(), AdminError> {
    if org::can_lead(&state.db, viewer.account_id, viewer.is_superadmin, unit)
        .await
        .map_err(db_error)?
    {
        Ok(())
    } else {
        Err(not_found("Page"))
    }
}

async fn webhook_of(state: &AppState, unit: Uuid) -> Result<Option<String>, String> {
    let row: Option<(Vec<u8>, Vec<u8>, i16)> = sqlx::query_as(
        "SELECT ciphertext, nonce, key_version FROM timer_webhooks WHERE unit_id = $1",
    )
    .bind(unit)
    .fetch_optional(&state.db)
    .await
    .map_err(|e| e.to_string())?;
    let Some((ct, nonce, version)) = row else {
        return Ok(None);
    };
    let url = state
        .vault
        .decrypt(version, &ct, &nonce, &webhook_aad(unit))
        .map_err(|e| format!("could not decrypt the webhook ({e})"))?;
    // Re-seal under the current vault key when it has moved on.
    if let Ok(sealed) = state.vault.encrypt(&url, &webhook_aad(unit))
        && sealed.key_version != version
    {
        let _ = sqlx::query(
            "UPDATE timer_webhooks SET ciphertext = $2, nonce = $3, key_version = $4
             WHERE unit_id = $1",
        )
        .bind(unit)
        .bind(sealed.ciphertext)
        .bind(sealed.nonce)
        .bind(sealed.key_version)
        .execute(&state.db)
        .await;
    }
    Ok(Some(url.to_string()))
}

#[derive(Deserialize)]
struct WebhookInput {
    url: Option<String>,
}

async fn set_webhook(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(unit): Path<Uuid>,
    Json(input): Json<WebhookInput>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    led_unit(&state, &viewer, unit).await?;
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
    let mut tx = state.db.begin().await.map_err(db_error)?;
    match url {
        Some(u) => {
            let sealed = state
                .vault
                .encrypt(u, &webhook_aad(unit))
                .map_err(|e| bad(format!("Could not store the webhook: {e}")))?;
            sqlx::query(
                "INSERT INTO timer_webhooks (unit_id, ciphertext, nonce, key_version, set_by)
                 VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT (unit_id) DO UPDATE SET ciphertext = EXCLUDED.ciphertext,
                     nonce = EXCLUDED.nonce, key_version = EXCLUDED.key_version,
                     set_by = EXCLUDED.set_by, set_at = NOW()",
            )
            .bind(unit)
            .bind(sealed.ciphertext)
            .bind(sealed.nonce)
            .bind(sealed.key_version)
            .bind(viewer.account_id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        }
        None => {
            sqlx::query("DELETE FROM timer_webhooks WHERE unit_id = $1")
                .bind(unit)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }
    }
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        if url.is_some() {
            "timers.webhook_set"
        } else {
            "timers.webhook_removed"
        },
        "org_unit",
        unit,
        json!({ "webhook": url.and_then(crate::reporter::webhook_id_suffix) }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn test_webhook(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    headers: HeaderMap,
    Path(unit): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    led_unit(&state, &viewer, unit).await?;
    let Some(url) = webhook_of(&state, unit).await.map_err(bad)? else {
        return Err(bad("Set a webhook first"));
    };
    post_as(
        &url,
        json!({ "embeds": [{
            "title": "Sovrel timer reminders are on",
            "description": "Timers posted for this page will be announced here an hour before they come out.",
            "color": 0x0DCAF0,
        }]}),
        WEBHOOK_NAME,
    )
    .await
    .map_err(|e| bad(format!("Discord didn't take the test message: {e}")))?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Sweep: structure timers in, reminders out, old timers deleted
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct SweepReport {
    pub added: u64,
    pub removed: u64,
    pub reminded: usize,
    pub failed: usize,
}

/// The timers the connected structures have right now, and the unit each is posted for: the
/// owning corporation's alliance page, or the corporation page when it isn't under one.
macro_rules! structure_timers {
    () => {
        "WITH want AS (
         SELECT cs.structure_id, cs.corporation_id, cs.system_id, cs.type_id, cs.name,
                CASE cs.state WHEN 'armor_reinforce' THEN 'armor'
                              WHEN 'hull_reinforce' THEN 'hull'
                              ELSE 'anchoring' END AS kind,
                cs.state_timer_end AS ends_at
         FROM corp_structures cs
         WHERE cs.state IN ('armor_reinforce', 'hull_reinforce', 'anchoring')
           AND cs.state_timer_end > NOW()
         UNION ALL
         SELECT cs.structure_id, cs.corporation_id, cs.system_id, cs.type_id, cs.name,
                'unanchoring', cs.unanchors_at
         FROM corp_structures cs WHERE cs.unanchors_at > NOW()
     ),
     placed AS (
         SELECT w.*, CASE WHEN p.kind = 'alliance' THEN p.id ELSE u.id END AS unit_id
         FROM want w
         JOIN org_units u ON u.kind = 'corporation' AND u.eve_id = w.corporation_id
         LEFT JOIN org_units p ON p.id = u.parent_id
     ) "
    };
}

pub async fn sweep(state: &AppState) -> Result<SweepReport, String> {
    let db = &state.db;
    let added = sqlx::query(concat!(
        structure_timers!(),
        "         INSERT INTO timers (unit_id, kind, side, system_id, structure_type, structure_name,
             owner, ends_at, source, structure_id)
         SELECT p.unit_id, p.kind, 'friendly', p.system_id, ty.name, p.name, ci.name,
                p.ends_at, 'structures', p.structure_id
         FROM placed p
         LEFT JOIN sde_types ty ON ty.type_id = p.type_id
         LEFT JOIN eve_corporation_info ci ON ci.corporation_id = p.corporation_id
         ON CONFLICT (structure_id, kind, ends_at) WHERE source = 'structures' DO UPDATE
             SET structure_name = EXCLUDED.structure_name, system_id = EXCLUDED.system_id
             WHERE timers.structure_name IS DISTINCT FROM EXCLUDED.structure_name
                OR timers.system_id <> EXCLUDED.system_id"
    ))
    .execute(db)
    .await
    .map_err(|e| format!("structure timers: {e}"))?
    .rows_affected();
    // Repaired, disconnected or moved on: a structure timer still ahead that the list no longer
    // has is wrong now.
    let removed = sqlx::query(concat!(
        structure_timers!(),
        "         DELETE FROM timers t
         WHERE t.source = 'structures' AND t.ends_at > NOW()
           AND NOT EXISTS (SELECT 1 FROM placed p WHERE p.structure_id = t.structure_id
                           AND p.kind = t.kind AND p.ends_at = t.ends_at)"
    ))
    .execute(db)
    .await
    .map_err(|e| format!("structure timers: {e}"))?
    .rows_affected();
    sqlx::query("DELETE FROM timers WHERE ends_at < NOW() - make_interval(days => $1)")
        .bind(KEEP_DAYS)
        .execute(db)
        .await
        .map_err(|e| format!("old timers: {e}"))?;
    let (reminded, failed) = remind(state).await?;
    Ok(SweepReport {
        added,
        removed,
        reminded,
        failed,
    })
}

#[derive(sqlx::FromRow)]
struct Due {
    id: Uuid,
    unit_id: Uuid,
    unit_name: String,
    kind: String,
    side: String,
    system_name: Option<String>,
    region_name: Option<String>,
    structure_type: Option<String>,
    structure_name: Option<String>,
    owner: Option<String>,
    notes: String,
    ends_at: DateTime<Utc>,
}

fn reminder_embed(t: &Due, now: DateTime<Utc>) -> Value {
    let (side, color) = side_of(&t.side);
    let mins = (t.ends_at - now).num_minutes().max(0);
    let what = t
        .structure_name
        .as_deref()
        .or(t.structure_type.as_deref())
        .unwrap_or("Structure");
    let mut lines = vec![format!(
        "**{}**{} in **{}**{}",
        escape_alert(what),
        match (&t.structure_name, &t.structure_type) {
            (Some(_), Some(ty)) => format!(" ({})", escape_alert(ty)),
            _ => String::new(),
        },
        escape_alert(t.system_name.as_deref().unwrap_or("an unknown system")),
        t.region_name
            .as_deref()
            .map(|r| format!(" ({})", escape_alert(r)))
            .unwrap_or_default(),
    )];
    if let Some(o) = &t.owner {
        lines.push(format!("Owner: {}", escape_alert(o)));
    }
    lines.push(side.to_string());
    let s = t.ends_at.timestamp();
    lines.push(format!("Comes out <t:{s}:F> (<t:{s}:R>)"));
    if !t.notes.is_empty() {
        lines.push(format!(
            "> {}",
            escape_alert(&t.notes).replace('\n', "\n> ")
        ));
    }
    json!({ "embeds": [{
        "title": format!("{} timer in {mins} minutes", kind_label(&t.kind)),
        "description": lines.join("\n"),
        "color": color,
        "footer": { "text": format!("Posted for {}", t.unit_name) },
    }]})
}

/// Posts the reminders that are due. Each timer is claimed before posting, so it is sent at
/// most once; a failed post is recorded and not retried, since a late reminder is noise.
async fn remind(state: &AppState) -> Result<(usize, usize), String> {
    let due: Vec<Due> = sqlx::query_as(
        "UPDATE timers t SET reminded_at = NOW()
         FROM org_units u
         WHERE u.id = t.unit_id AND t.reminded_at IS NULL AND t.ends_at > NOW()
           AND t.ends_at <= NOW() + make_interval(mins => $1)
         RETURNING t.id, t.unit_id, u.name AS unit_name, t.kind, t.side,
             (SELECT name FROM sde_solar_systems WHERE solar_system_id = t.system_id) AS system_name,
             (SELECT r.name FROM sde_solar_systems s JOIN sde_regions r ON r.region_id = s.region_id
              WHERE s.solar_system_id = t.system_id) AS region_name,
             t.structure_type, t.structure_name, t.owner, t.notes, t.ends_at",
    )
    .bind(REMIND_WITHIN_MINUTES as i32)
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("reminders: {e}"))?;
    let (mut sent, mut failed) = (0, 0);
    for t in &due {
        let error = match webhook_of(state, t.unit_id).await {
            Ok(None) => continue,
            Ok(Some(url)) => post_as(&url, reminder_embed(t, Utc::now()), WEBHOOK_NAME)
                .await
                .err(),
            Err(e) => Some(e),
        };
        match error {
            None => sent += 1,
            Some(e) => {
                failed += 1;
                tracing::warn!(timer = %t.id, error = %e, "Timer reminder not sent");
                let _ = sqlx::query("UPDATE timers SET remind_error = $2 WHERE id = $1")
                    .bind(t.id)
                    .bind(&e)
                    .execute(&state.db)
                    .await;
            }
        }
    }
    Ok((sent, failed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    #[test]
    fn reach_follows_membership_leadership_and_the_permission() {
        // Member of coalition 1 › alliance 2 › corp 3; leads corp 3's sibling 4.
        let r = reach(vec![u(1), u(2), u(3)], vec![u(4)], false);
        assert_eq!(r.visible, vec![u(1), u(2), u(3), u(4)]);
        assert_eq!(r.postable, vec![u(4)]);
        let r = reach(vec![u(1), u(2), u(3)], vec![u(4)], true);
        assert_eq!(r.postable, vec![u(1), u(2), u(3), u(4)]);
        // No membership, no leadership: sees nothing.
        let r = reach(vec![], vec![], true);
        assert!(r.visible.is_empty() && r.postable.is_empty());
    }

    fn input(ends_at: DateTime<Utc>) -> TimerInput {
        TimerInput {
            unit_id: u(1),
            kind: "armor".into(),
            side: "hostile".into(),
            system_id: 30000142,
            structure_type: Some("  Astrahus ".into()),
            structure_name: Some(String::new()),
            owner: None,
            notes: "  form up at the staging  ".into(),
            ends_at,
        }
    }

    #[test]
    fn checks_times_and_text() {
        let now = Utc::now();
        let c = check(&input(now + Duration::hours(3)), now).unwrap();
        assert_eq!(c.structure_type.as_deref(), Some("Astrahus"));
        assert_eq!(c.structure_name, None);
        assert_eq!(c.notes, "form up at the staging");
        assert!(check(&input(now - Duration::minutes(1)), now).is_err());
        assert!(check(&input(now + Duration::days(31)), now).is_err());
        let mut bad_kind = input(now + Duration::hours(1));
        bad_kind.kind = "shield".into();
        assert!(check(&bad_kind, now).is_err());
        let mut long = input(now + Duration::hours(1));
        long.owner = Some("x".repeat(MAX_TEXT + 1));
        assert!(check(&long, now).is_err());
        let mut ctl = input(now + Duration::hours(1));
        ctl.structure_name = Some("a\u{7}b".into());
        assert!(check(&ctl, now).is_err());
    }

    #[test]
    fn reminder_escapes_player_text_and_names_the_reach() {
        let now = Utc::now();
        let t = Due {
            id: u(9),
            unit_id: u(1),
            unit_name: "Example Alliance".into(),
            kind: "hull".into(),
            side: "friendly".into(),
            system_name: Some("Jita".into()),
            region_name: Some("The Forge".into()),
            structure_type: Some("Astrahus".into()),
            structure_name: Some("Home **base** @everyone".into()),
            owner: Some("Example Corp".into()),
            notes: "bring https://example.com\nlogi".into(),
            ends_at: now + Duration::minutes(58),
        };
        let v = reminder_embed(&t, now);
        let e = &v["embeds"][0];
        assert_eq!(e["title"], "Hull timer in 58 minutes");
        let d = e["description"].as_str().unwrap();
        assert!(d.contains("Home \\*\\*base\\*\\*"), "{d}");
        assert!(!d.contains("https://example.com"), "{d}");
        assert!(d.contains("> logi"), "{d}");
        assert!(d.contains("Ours: defend"));
        assert_eq!(e["footer"]["text"], "Posted for Example Alliance");
        assert_eq!(e["color"], 0xFFC107);
    }
}
