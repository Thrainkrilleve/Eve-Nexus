// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Fleets and PAPs (migration 0038, docs/design/fleets.md).
//!
//! - **Reach:** a fleet is posted for one org unit, as on the timer board. Members of that unit
//!   and of every unit under it see the fleet; leaders of it or of a unit above it see who was
//!   there. Everyone else gets 404.
//! - **Who creates:** pilots holding `ops.fleets.manage` for their own units; leaders for the
//!   units they lead and everything below. The creator manages the fleet while they still may
//!   post there; leaders of its unit manage it too, and only they delete it.
//! - **Tracking with EVE** (`ops.fleets.track`, every 5 minutes): while a fleet is tracked, its
//!   FC character's EVE fleet is read and everyone in it gets a PAP. The character needs the
//!   *Fleet command* category and must be the fleet boss. Tracking stops after 12 hours.
//! - **PAP links:** a link the FC pastes in fleet chat. A pilot who can see the fleet claims a
//!   PAP for their own characters. Only a SHA-256 of the code is stored.
//! - **Statistics:** leaders of a unit see participation for it and everything below, per pilot,
//!   corporation and fleet type. The CSV export is written to the audit log.
//! - Fleets and PAPs are deleted after a year. Creating, ending and deleting fleets, opening
//!   links, removing PAPs and exports are written to the audit log.

use crate::{
    AppState,
    account::{names_for, types_for},
    admin::{AdminError, audit, bad, db_error, not_found},
    client_ip::ClientIp,
    org, pilot,
    session::{self, CurrentAccount},
    tokens::{self, RefreshError},
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Duration, Utc};
use esi_engine::client::EsiError;
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use uuid::Uuid;

pub const MANAGE: &str = "ops.fleets.manage";
pub const TRACK_QUEUE: &str = "ops.fleets.track";
/// The *Fleet command* category's scope: read the character's fleet and, as boss, its members.
pub const FLEET_SCOPE: &str = "esi-fleets.read_fleet.v1";
/// Tracking stops on its own after this long.
const TRACK_HOURS: i64 = 12;
/// A tracked fleet is read again after this long (the sweep runs every 5 minutes).
const TRACK_EVERY_SECS: i64 = 240;
const KEEP_DAYS: i32 = 365;
const LINK_MINUTES: (i64, i64, i64) = (15, 60, 240);
/// Fleets listed: the last 90 days, plus any still running.
const LIST_DAYS: i32 = 90;
const MAX_NAME: usize = 100;
const MAX_CLAIM: usize = 50;

pub const KINDS: &[(&str, &str)] = &[
    ("cta", "CTA"),
    ("stratop", "Strategic op"),
    ("roam", "Roam"),
    ("home_defense", "Home defense"),
    ("mining", "Mining"),
    ("training", "Training"),
    ("other", "Other"),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/fleets", get(list).post(create))
        .route("/fleets/mine", get(mine))
        .route("/fleets/pap/{code}", get(link_info).post(claim))
        .route("/fleets/units/{unit}/stats", get(stats))
        .route("/fleets/units/{unit}/stats.csv", get(stats_csv))
        .route("/fleets/{id}", get(detail).put(update).delete(remove))
        .route("/fleets/{id}/link", post(open_link).delete(close_link))
        .route("/fleets/{id}/record", post(record_now))
        .route(
            "/fleets/{id}/paps/{character}",
            axum::routing::delete(remove_pap),
        )
}

// ---------------------------------------------------------------------------
// Who sees and who manages
// ---------------------------------------------------------------------------

struct Reach {
    /// Units whose fleets the viewer sees.
    visible: BTreeSet<Uuid>,
    /// Units the viewer may create fleets for.
    postable: BTreeSet<Uuid>,
    /// Units the viewer leads: they see who was in those fleets.
    led: BTreeSet<Uuid>,
    account: Uuid,
}

async fn reach_of(state: &AppState, viewer: &CurrentAccount) -> Result<Reach, AdminError> {
    let members = org::member_chain(&state.db, viewer.account_id)
        .await
        .map_err(db_error)?;
    let led = org::led_units(&state.db, viewer.account_id, viewer.is_superadmin)
        .await
        .map_err(db_error)?;
    Ok(reach(
        members,
        led,
        viewer.has_permission(MANAGE),
        viewer.account_id,
    ))
}

fn reach(members: Vec<Uuid>, led: Vec<Uuid>, manages: bool, account: Uuid) -> Reach {
    Reach {
        visible: members.iter().chain(&led).copied().collect(),
        postable: led
            .iter()
            .chain(if manages { members.iter() } else { [].iter() })
            .copied()
            .collect(),
        led: led.into_iter().collect(),
        account,
    }
}

/// What the viewer may do with one fleet.
#[derive(Debug, PartialEq, Clone, Copy, Serialize)]
struct Rights {
    /// Sees the fleet at all.
    see: bool,
    /// Sees who was there.
    see_paps: bool,
    /// Edits, ends, tracks, opens links, removes PAPs.
    manage: bool,
    /// Deletes the fleet.
    delete: bool,
}

fn rights(reach: &Reach, unit: Uuid, created_by: Option<Uuid>) -> Rights {
    let leads = reach.led.contains(&unit);
    let creator = created_by == Some(reach.account) && reach.postable.contains(&unit);
    let manage = leads || creator;
    Rights {
        see: reach.visible.contains(&unit) || manage,
        see_paps: manage,
        manage,
        delete: leads,
    }
}

#[derive(sqlx::FromRow)]
struct FleetKey {
    unit_id: Uuid,
    created_by: Option<Uuid>,
    ended_at: Option<DateTime<Utc>>,
    fc_character_id: Option<i64>,
    name: String,
}

/// The fleet and the viewer's rights on it; 404 when they can't see it.
async fn fleet_for(
    state: &AppState,
    reach: &Reach,
    id: Uuid,
) -> Result<(FleetKey, Rights), AdminError> {
    let row: Option<FleetKey> = sqlx::query_as(
        "SELECT unit_id, created_by, ended_at, fc_character_id, name FROM fleets WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let Some(f) = row else {
        return Err(not_found("Fleet"));
    };
    let r = rights(reach, f.unit_id, f.created_by);
    if !r.see {
        return Err(not_found("Fleet"));
    }
    Ok((f, r))
}

fn must_manage(r: Rights) -> Result<(), AdminError> {
    if r.manage {
        Ok(())
    } else {
        Err(bad(
            "Only the fleet's creator and leaders of its page can change it",
        ))
    }
}

// ---------------------------------------------------------------------------
// GET /api/v1/fleets
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct FleetRow {
    id: Uuid,
    unit_id: Uuid,
    unit_name: String,
    unit_kind: String,
    name: String,
    kind: String,
    doctrine: String,
    fc_character_id: Option<i64>,
    fc_name: Option<String>,
    #[serde(skip)]
    created_by: Option<Uuid>,
    created_by_name: Option<String>,
    started_at: DateTime<Utc>,
    ended_at: Option<DateTime<Utc>>,
    tracking: bool,
    tracked_at: Option<DateTime<Utc>>,
    track_error: Option<String>,
    link_expires_at: Option<DateTime<Utc>>,
    pap_count: i64,
    /// The viewer's characters with a PAP on this fleet.
    my_paps: i64,
    #[sqlx(skip)]
    rights: Option<Rights>,
}

macro_rules! fleet_select {
    () => {
        "SELECT f.id, f.unit_id, u.name AS unit_name, u.kind AS unit_kind, f.name, f.kind,
        f.doctrine, f.fc_character_id, fc.character_name AS fc_name, f.created_by,
        cm.character_name AS created_by_name, f.started_at, f.ended_at,
        COALESCE(f.ended_at IS NULL AND f.tracking_until > NOW(), FALSE) AS tracking, f.tracked_at,
        f.track_error,
        CASE WHEN f.link_expires_at > NOW() THEN f.link_expires_at END AS link_expires_at,
        (SELECT COUNT(*) FROM fleet_paps p WHERE p.fleet_id = f.id) AS pap_count,
        (SELECT COUNT(*) FROM fleet_paps p JOIN characters x USING (character_id)
         WHERE p.fleet_id = f.id AND x.account_id = $1) AS my_paps
     FROM fleets f
     JOIN org_units u ON u.id = f.unit_id
     LEFT JOIN characters fc ON fc.character_id = f.fc_character_id
     LEFT JOIN characters cm ON cm.account_id = f.created_by AND cm.is_main "
    };
}

#[derive(Serialize, sqlx::FromRow)]
struct UnitRow {
    id: Uuid,
    kind: String,
    name: String,
    #[sqlx(skip)]
    can_post: bool,
    #[sqlx(skip)]
    leads: bool,
}

#[derive(Serialize, sqlx::FromRow)]
struct MyCharacter {
    character_id: i64,
    character_name: String,
    is_main: bool,
    /// Shares *Fleet command*, so it can be the tracked FC.
    can_track: bool,
}

#[derive(Serialize)]
struct ListView {
    fleets: Vec<FleetRow>,
    /// Units the viewer may post for or leads (statistics).
    units: Vec<UnitRow>,
    characters: Vec<MyCharacter>,
    kinds: Vec<KindView>,
    now: DateTime<Utc>,
}

#[derive(Serialize)]
struct KindView {
    key: &'static str,
    label: &'static str,
}

async fn my_characters(state: &AppState, account: Uuid) -> Result<Vec<MyCharacter>, AdminError> {
    sqlx::query_as(
        "SELECT c.character_id, c.character_name, c.is_main,
                COALESCE(t.status IN ('valid', 'missing_scopes')
                         AND $2 = ANY(t.granted_scopes), FALSE) AS can_track
         FROM characters c LEFT JOIN esi_tokens t USING (character_id)
         WHERE c.account_id = $1
         ORDER BY c.is_main DESC, c.character_name",
    )
    .bind(account)
    .bind(FLEET_SCOPE)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)
}

async fn list(
    State(state): State<AppState>,
    viewer: CurrentAccount,
) -> Result<Json<ListView>, AdminError> {
    let reach = reach_of(&state, &viewer).await?;
    let visible: Vec<Uuid> = reach.visible.iter().copied().collect();
    let mut fleets: Vec<FleetRow> = sqlx::query_as(concat!(
        fleet_select!(),
        "WHERE (f.unit_id = ANY($2) OR f.created_by = $1)
           AND (f.ended_at IS NULL OR f.started_at > NOW() - make_interval(days => $3))
         ORDER BY f.ended_at IS NULL DESC, f.started_at DESC
         LIMIT 500"
    ))
    .bind(viewer.account_id)
    .bind(&visible)
    .bind(LIST_DAYS)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    fleets.retain_mut(|f| {
        let r = rights(&reach, f.unit_id, f.created_by);
        f.rights = Some(r);
        if !r.manage {
            f.track_error = None;
            f.link_expires_at = None;
        }
        r.see
    });
    let wanted: Vec<Uuid> = reach.postable.union(&reach.led).copied().collect();
    let mut units: Vec<UnitRow> = sqlx::query_as(
        "SELECT id, kind, name FROM org_units WHERE id = ANY($1)
         ORDER BY CASE kind WHEN 'coalition' THEN 0 WHEN 'alliance' THEN 1 ELSE 2 END, name",
    )
    .bind(&wanted)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    for u in &mut units {
        u.can_post = reach.postable.contains(&u.id);
        u.leads = reach.led.contains(&u.id);
    }
    Ok(Json(ListView {
        fleets,
        units,
        characters: my_characters(&state, viewer.account_id).await?,
        kinds: KINDS
            .iter()
            .map(|(key, label)| KindView { key, label })
            .collect(),
        now: Utc::now(),
    }))
}

// ---------------------------------------------------------------------------
// POST /api/v1/fleets, PUT and DELETE /api/v1/fleets/{id}
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateInput {
    unit_id: Uuid,
    name: String,
    kind: String,
    #[serde(default)]
    doctrine: String,
    /// One of the creator's characters, to track with EVE.
    #[serde(default)]
    fc_character_id: Option<i64>,
    #[serde(default)]
    track: bool,
    /// Open a PAP link for this many minutes.
    #[serde(default)]
    link_minutes: Option<i64>,
}

fn clean_name(name: &str) -> Result<String, AdminError> {
    let n = name.trim();
    if n.is_empty() {
        return Err(bad("Give the fleet a name"));
    }
    if n.chars().count() > MAX_NAME {
        return Err(bad("The name is too long (100 characters at most)"));
    }
    Ok(n.to_string())
}

fn clean_doctrine(d: &str) -> Result<String, AdminError> {
    let d = d.trim();
    if d.chars().count() > MAX_NAME {
        return Err(bad("The doctrine is too long (100 characters at most)"));
    }
    Ok(d.to_string())
}

fn check_kind(kind: &str) -> Result<(), AdminError> {
    if KINDS.iter().any(|(k, _)| *k == kind) {
        Ok(())
    } else {
        Err(bad("Pick a fleet type"))
    }
}

fn link_minutes(m: i64) -> Result<i64, AdminError> {
    let (min, _, max) = LINK_MINUTES;
    if (min..=max).contains(&m) {
        Ok(m)
    } else {
        Err(bad(format!("A PAP link stays open {min} to {max} minutes")))
    }
}

/// A new link code for the URL, and the hash that is stored.
fn new_link() -> (String, Vec<u8>) {
    let mut buf = [0u8; 24];
    rand::rng().fill_bytes(&mut buf);
    let code = URL_SAFE_NO_PAD.encode(buf);
    let hash = link_hash(&code);
    (code, hash)
}

fn link_hash(code: &str) -> Vec<u8> {
    Sha256::digest(code.as_bytes()).to_vec()
}

/// The FC character must be the viewer's own.
async fn own_character(state: &AppState, account: Uuid, character: i64) -> Result<(), AdminError> {
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM characters WHERE character_id = $1 AND account_id = $2)",
    )
    .bind(character)
    .bind(account)
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    if ok {
        Ok(())
    } else {
        Err(bad("Pick one of your own characters as the FC"))
    }
}

#[derive(Serialize)]
struct Created {
    id: Uuid,
    /// The PAP link's code, shown once. Only its hash is stored.
    link_code: Option<String>,
    link_expires_at: Option<DateTime<Utc>>,
}

async fn create(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<CreateInput>,
) -> Result<(StatusCode, Json<Created>), AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    if !reach.postable.contains(&input.unit_id) {
        return Err(bad(
            "You can't create fleets there. Leaders create them for the pages they lead; pilots with fleet rights for their own corporation, alliance or coalition.",
        ));
    }
    let name = clean_name(&input.name)?;
    let doctrine = clean_doctrine(&input.doctrine)?;
    check_kind(&input.kind)?;
    if let Some(c) = input.fc_character_id {
        own_character(&state, viewer.account_id, c).await?;
    }
    if input.track && input.fc_character_id.is_none() {
        return Err(bad("Pick the FC character to track with EVE"));
    }
    let link = input.link_minutes.map(link_minutes).transpose()?;
    let (code, hash) = match link {
        Some(_) => {
            let (c, h) = new_link();
            (Some(c), Some(h))
        }
        None => (None, None),
    };
    let expires = link.map(|m| Utc::now() + Duration::minutes(m));
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO fleets (unit_id, name, kind, doctrine, fc_character_id, created_by,
             tracking_until, link_hash, link_expires_at)
         VALUES ($1, $2, $3, $4, $5, $6,
             CASE WHEN $7 THEN NOW() + make_interval(hours => $8) END, $9, $10)
         RETURNING id",
    )
    .bind(input.unit_id)
    .bind(&name)
    .bind(&input.kind)
    .bind(&doctrine)
    .bind(input.fc_character_id)
    .bind(viewer.account_id)
    .bind(input.track)
    .bind(TRACK_HOURS as i32)
    .bind(&hash)
    .bind(expires)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "fleets.created",
        "fleet",
        id,
        json!({
            "unit_id": input.unit_id,
            "name": name,
            "kind": input.kind,
            "track": input.track,
            "link_minutes": link,
        }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    if input.track {
        track_soon(&state.db).await;
    }
    Ok((
        StatusCode::CREATED,
        Json(Created {
            id,
            link_code: code,
            link_expires_at: expires,
        }),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateInput {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    doctrine: Option<String>,
    /// Another of the viewer's characters as the tracked FC.
    #[serde(default)]
    fc_character_id: Option<i64>,
    #[serde(default)]
    track: Option<bool>,
    /// True ends the fleet (stops tracking and closes the link).
    #[serde(default)]
    end: bool,
}

async fn update(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<UpdateInput>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    let (fleet, r) = fleet_for(&state, &reach, id).await?;
    must_manage(r)?;
    if fleet.ended_at.is_some() && (input.track == Some(true) || input.end) {
        return Err(bad("This fleet has ended"));
    }
    let name = input.name.as_deref().map(clean_name).transpose()?;
    let doctrine = input.doctrine.as_deref().map(clean_doctrine).transpose()?;
    if let Some(k) = &input.kind {
        check_kind(k)?;
    }
    if let Some(c) = input.fc_character_id {
        own_character(&state, viewer.account_id, c).await?;
    }
    let fc = input.fc_character_id.or(fleet.fc_character_id);
    if input.track == Some(true) && fc.is_none() {
        return Err(bad("Pick the FC character to track with EVE"));
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query(
        "UPDATE fleets SET
            name = COALESCE($2, name),
            kind = COALESCE($3, kind),
            doctrine = COALESCE($4, doctrine),
            fc_character_id = $5,
            tracking_until = CASE
                WHEN $7 THEN NULL
                WHEN $6 IS TRUE THEN NOW() + make_interval(hours => $8)
                WHEN $6 IS FALSE THEN NULL
                ELSE tracking_until END,
            track_error = CASE WHEN $6 IS NOT NULL OR $7 THEN NULL ELSE track_error END,
            ended_at = CASE WHEN $7 THEN NOW() ELSE ended_at END,
            link_hash = CASE WHEN $7 THEN NULL ELSE link_hash END,
            link_expires_at = CASE WHEN $7 THEN NULL ELSE link_expires_at END
         WHERE id = $1",
    )
    .bind(id)
    .bind(&name)
    .bind(&input.kind)
    .bind(&doctrine)
    .bind(fc)
    .bind(input.track)
    .bind(input.end)
    .bind(TRACK_HOURS as i32)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        if input.end {
            "fleets.ended"
        } else {
            "fleets.updated"
        },
        "fleet",
        id,
        json!({
            "name": name,
            "kind": input.kind,
            "doctrine": doctrine,
            "fc_character_id": fc,
            "track": input.track,
        }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    if input.track == Some(true) {
        track_soon(&state.db).await;
    }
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
    let (fleet, r) = fleet_for(&state, &reach, id).await?;
    if !r.delete {
        return Err(bad("Only leaders of the fleet's page can delete it"));
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let paps: i64 = sqlx::query_scalar(
        "WITH d AS (DELETE FROM fleet_paps WHERE fleet_id = $1 RETURNING 1) SELECT COUNT(*) FROM d",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    sqlx::query("DELETE FROM fleets WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "fleets.deleted",
        "fleet",
        id,
        json!({ "name": fleet.name, "unit_id": fleet.unit_id, "paps": paps }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// GET /api/v1/fleets/{id}
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct PapRow {
    character_id: i64,
    /// From Sovrel when registered; otherwise looked up.
    character_name: Option<String>,
    /// Registered in Sovrel: the account's main.
    main_id: Option<i64>,
    main_name: Option<String>,
    corporation_id: Option<i64>,
    ship_type_id: Option<i32>,
    solar_system_id: Option<i32>,
    system_name: Option<String>,
    source: String,
    recorded_at: DateTime<Utc>,
    /// One of the viewer's characters.
    mine: bool,
}

#[derive(Serialize)]
struct DetailView {
    fleet: FleetRow,
    /// Everyone, for those who see who was there; otherwise only the viewer's characters.
    paps: Vec<PapRow>,
    names: HashMap<i64, String>,
    types: HashMap<i32, crate::account::TypeView>,
}

async fn detail(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Path(id): Path<Uuid>,
) -> Result<Json<DetailView>, AdminError> {
    let reach = reach_of(&state, &viewer).await?;
    let (_, r) = fleet_for(&state, &reach, id).await?;
    let mut fleet: FleetRow = sqlx::query_as(concat!(fleet_select!(), "WHERE f.id = $2"))
        .bind(viewer.account_id)
        .bind(id)
        .fetch_one(&state.db)
        .await
        .map_err(db_error)?;
    fleet.rights = Some(r);
    if !r.manage {
        fleet.track_error = None;
        fleet.link_expires_at = None;
    }
    let mut paps: Vec<PapRow> = sqlx::query_as(
        "SELECT p.character_id, c.character_name, m.character_id AS main_id, m.character_name AS main_name,
                c.corporation_id, p.ship_type_id, p.solar_system_id, s.name AS system_name,
                p.source, p.recorded_at, COALESCE(c.account_id = $2, FALSE) AS mine
         FROM fleet_paps p
         LEFT JOIN characters c ON c.character_id = p.character_id
         LEFT JOIN characters m ON m.account_id = c.account_id AND m.is_main
         LEFT JOIN sde_solar_systems s ON s.solar_system_id = p.solar_system_id
         WHERE p.fleet_id = $1 AND ($3 OR c.account_id = $2)
         ORDER BY p.recorded_at, p.character_id",
    )
    .bind(id)
    .bind(viewer.account_id)
    .bind(r.see_paps)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let ids: BTreeSet<i64> = paps
        .iter()
        .flat_map(|p| {
            [
                p.character_name.is_none().then_some(p.character_id),
                p.corporation_id,
            ]
        })
        .flatten()
        .collect();
    let names = names_for(&state, ids).await?;
    for p in &mut paps {
        if p.character_name.is_none() {
            p.character_name = Some(
                names
                    .get(&p.character_id)
                    .cloned()
                    .unwrap_or_else(|| format!("#{}", p.character_id)),
            );
        }
    }
    let types = types_for(&state, paps.iter().filter_map(|p| p.ship_type_id)).await?;
    Ok(Json(DetailView {
        fleet,
        paps,
        names,
        types,
    }))
}

// ---------------------------------------------------------------------------
// PAP links
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkInput {
    minutes: i64,
}

async fn open_link(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<LinkInput>,
) -> Result<Json<Created>, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    let (fleet, r) = fleet_for(&state, &reach, id).await?;
    must_manage(r)?;
    if fleet.ended_at.is_some() {
        return Err(bad("This fleet has ended"));
    }
    let minutes = link_minutes(input.minutes)?;
    let (code, hash) = new_link();
    let expires = Utc::now() + Duration::minutes(minutes);
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query("UPDATE fleets SET link_hash = $2, link_expires_at = $3 WHERE id = $1")
        .bind(id)
        .bind(&hash)
        .bind(expires)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "fleets.link_opened",
        "fleet",
        id,
        json!({ "minutes": minutes }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(Created {
        id,
        link_code: Some(code),
        link_expires_at: Some(expires),
    }))
}

async fn close_link(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    let (_, r) = fleet_for(&state, &reach, id).await?;
    must_manage(r)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query("UPDATE fleets SET link_hash = NULL, link_expires_at = NULL WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "fleets.link_closed",
        "fleet",
        id,
        json!({}),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(sqlx::FromRow)]
struct LinkedFleet {
    id: Uuid,
    unit_id: Uuid,
    created_by: Option<Uuid>,
}

/// The fleet behind an open link that the viewer can see; 404 otherwise (an unknown code,
/// a closed or expired link, and someone else's fleet all look the same).
async fn linked_fleet(
    state: &AppState,
    reach: &Reach,
    code: &str,
) -> Result<LinkedFleet, AdminError> {
    let f: Option<LinkedFleet> = sqlx::query_as(
        "SELECT id, unit_id, created_by FROM fleets
         WHERE link_hash = $1 AND link_expires_at > NOW() AND ended_at IS NULL",
    )
    .bind(link_hash(code))
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    match f {
        Some(f) if rights(reach, f.unit_id, f.created_by).see => Ok(f),
        _ => Err(not_found("PAP link")),
    }
}

#[derive(Serialize)]
struct LinkView {
    fleet: FleetRow,
    /// The viewer's characters, and which already have a PAP here.
    characters: Vec<ClaimCharacter>,
}

#[derive(Serialize, sqlx::FromRow)]
struct ClaimCharacter {
    character_id: i64,
    character_name: String,
    is_main: bool,
    has_pap: bool,
}

async fn link_info(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Path(code): Path<String>,
) -> Result<Json<LinkView>, AdminError> {
    let reach = reach_of(&state, &viewer).await?;
    let f = linked_fleet(&state, &reach, &code).await?;
    let mut fleet: FleetRow = sqlx::query_as(concat!(fleet_select!(), "WHERE f.id = $2"))
        .bind(viewer.account_id)
        .bind(f.id)
        .fetch_one(&state.db)
        .await
        .map_err(db_error)?;
    fleet.track_error = None;
    let characters = sqlx::query_as(
        "SELECT c.character_id, c.character_name, c.is_main,
                EXISTS (SELECT 1 FROM fleet_paps p
                        WHERE p.fleet_id = $2 AND p.character_id = c.character_id) AS has_pap
         FROM characters c WHERE c.account_id = $1
         ORDER BY c.is_main DESC, c.character_name",
    )
    .bind(viewer.account_id)
    .bind(f.id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(LinkView { fleet, characters }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaimInput {
    character_ids: Vec<i64>,
}

async fn claim(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    headers: HeaderMap,
    Path(code): Path<String>,
    Json(input): Json<ClaimInput>,
) -> Result<Json<Value>, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    let f = linked_fleet(&state, &reach, &code).await?;
    if input.character_ids.is_empty() || input.character_ids.len() > MAX_CLAIM {
        return Err(bad("Tick the characters that were in the fleet"));
    }
    // Only the viewer's own characters; anything else is ignored rather than revealed.
    let added: i64 = sqlx::query_scalar(
        "WITH ins AS (
             INSERT INTO fleet_paps (fleet_id, character_id, source, recorded_by)
             SELECT $1, c.character_id, 'link', $2 FROM characters c
             WHERE c.account_id = $2 AND c.character_id = ANY($3)
             ON CONFLICT (fleet_id, character_id) DO NOTHING
             RETURNING 1)
         SELECT COUNT(*) FROM ins",
    )
    .bind(f.id)
    .bind(viewer.account_id)
    .bind(&input.character_ids)
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(json!({ "added": added })))
}

// ---------------------------------------------------------------------------
// DELETE /api/v1/fleets/{id}/paps/{character}
// ---------------------------------------------------------------------------

async fn remove_pap(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path((id, character)): Path<(Uuid, i64)>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    let (_, r) = fleet_for(&state, &reach, id).await?;
    must_manage(r)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let gone = sqlx::query("DELETE FROM fleet_paps WHERE fleet_id = $1 AND character_id = $2")
        .bind(id)
        .bind(character)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?
        .rows_affected();
    if gone == 0 {
        return Err(not_found("PAP"));
    }
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "fleets.pap_removed",
        "fleet",
        id,
        json!({ "character_id": character }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// GET /api/v1/fleets/mine
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct MyPap {
    fleet_id: Uuid,
    fleet_name: String,
    kind: String,
    unit_name: String,
    character_id: i64,
    character_name: String,
    started_at: DateTime<Utc>,
    source: String,
}

async fn mine(
    State(state): State<AppState>,
    viewer: CurrentAccount,
) -> Result<Json<Vec<MyPap>>, AdminError> {
    // A pilot's own PAPs, on every fleet; the fleet's name and page are what they joined.
    let rows = sqlx::query_as(
        "SELECT f.id AS fleet_id, f.name AS fleet_name, f.kind, u.name AS unit_name,
                c.character_id, c.character_name, f.started_at, p.source
         FROM fleet_paps p
         JOIN characters c ON c.character_id = p.character_id
         JOIN fleets f ON f.id = p.fleet_id
         JOIN org_units u ON u.id = f.unit_id
         WHERE c.account_id = $1
         ORDER BY f.started_at DESC
         LIMIT 1000",
    )
    .bind(viewer.account_id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(rows))
}

// ---------------------------------------------------------------------------
// Statistics
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct StatsQuery {
    #[serde(default)]
    days: Option<i32>,
}

#[derive(Serialize, sqlx::FromRow)]
struct PilotStat {
    account_id: Uuid,
    main_id: i64,
    main_name: String,
    corporation_id: i64,
    paps: i64,
    fleets: i64,
    last_pap: Option<DateTime<Utc>>,
}

#[derive(Serialize)]
struct CorpStat {
    corporation_id: i64,
    mains: i64,
    active_mains: i64,
    paps: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct KindStat {
    kind: String,
    fleets: i64,
    paps: i64,
}

#[derive(Serialize)]
struct StatsView {
    unit: UnitRow,
    days: i32,
    fleets: i64,
    paps: i64,
    /// Member accounts with at least one PAP.
    active_pilots: i64,
    pilots: Vec<PilotStat>,
    corporations: Vec<CorpStat>,
    kinds: Vec<KindStat>,
    names: HashMap<i64, String>,
}

fn stats_days(d: Option<i32>) -> Result<i32, AdminError> {
    match d.unwrap_or(30) {
        d @ (30 | 90 | 365) => Ok(d),
        _ => Err(bad("Pick 30, 90 or 365 days")),
    }
}

/// Members per corporation, from per-pilot rows. Pure, so it is unit-tested.
fn per_corporation(pilots: &[PilotStat]) -> Vec<CorpStat> {
    let mut by: BTreeMap<i64, CorpStat> = BTreeMap::new();
    for p in pilots {
        let c = by.entry(p.corporation_id).or_insert(CorpStat {
            corporation_id: p.corporation_id,
            mains: 0,
            active_mains: 0,
            paps: 0,
        });
        c.mains += 1;
        c.paps += p.paps;
        if p.paps > 0 {
            c.active_mains += 1;
        }
    }
    let mut out: Vec<CorpStat> = by.into_values().collect();
    out.sort_by(|a, b| {
        b.paps
            .cmp(&a.paps)
            .then(a.corporation_id.cmp(&b.corporation_id))
    });
    out
}

async fn load_stats(
    state: &AppState,
    viewer: &CurrentAccount,
    unit: Uuid,
    days: i32,
) -> Result<StatsView, AdminError> {
    let reach = reach_of(state, viewer).await?;
    if !reach.led.contains(&unit) {
        return Err(not_found("Page"));
    }
    let led: Vec<Uuid> = reach.led.iter().copied().collect();
    // The unit and everything under it that the viewer leads (leaves out what they can't see).
    let units: Vec<Uuid> = sqlx::query_scalar(
        "WITH RECURSIVE down AS (
             SELECT id FROM org_units WHERE id = $1
             UNION SELECT u.id FROM org_units u JOIN down ON u.parent_id = down.id)
         SELECT id FROM down WHERE id = ANY($2)",
    )
    .bind(unit)
    .bind(&led)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let row: UnitRow = sqlx::query_as("SELECT id, kind, name FROM org_units WHERE id = $1")
        .bind(unit)
        .fetch_one(&state.db)
        .await
        .map_err(db_error)?;
    let (fleets, paps): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(DISTINCT f.id), COUNT(p.character_id)
         FROM fleets f LEFT JOIN fleet_paps p ON p.fleet_id = f.id
         WHERE f.unit_id = ANY($1) AND f.started_at > NOW() - make_interval(days => $2)",
    )
    .bind(&units)
    .bind(days)
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    // Every member account (main in the unit or below), with its PAPs on these fleets.
    let pilots: Vec<PilotStat> = sqlx::query_as(
        "WITH members AS (
             SELECT c.account_id, c.character_id AS main_id, c.character_name AS main_name,
                    c.corporation_id
             FROM characters c
             WHERE c.is_main AND org_base_unit(c.corporation_id, c.alliance_id) = ANY($1)),
         theirs AS (
             SELECT x.account_id, p.fleet_id, p.recorded_at
             FROM fleet_paps p
             JOIN fleets f ON f.id = p.fleet_id
             JOIN characters x ON x.character_id = p.character_id
             WHERE f.unit_id = ANY($1) AND f.started_at > NOW() - make_interval(days => $2))
         SELECT m.account_id, m.main_id, m.main_name, m.corporation_id,
                COUNT(t.fleet_id) AS paps, COUNT(DISTINCT t.fleet_id) AS fleets,
                MAX(t.recorded_at) AS last_pap
         FROM members m LEFT JOIN theirs t ON t.account_id = m.account_id
         GROUP BY m.account_id, m.main_id, m.main_name, m.corporation_id
         ORDER BY paps DESC, m.main_name
         LIMIT 5000",
    )
    .bind(&units)
    .bind(days)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let kinds: Vec<KindStat> = sqlx::query_as(
        "SELECT f.kind, COUNT(DISTINCT f.id) AS fleets, COUNT(p.character_id) AS paps
         FROM fleets f LEFT JOIN fleet_paps p ON p.fleet_id = f.id
         WHERE f.unit_id = ANY($1) AND f.started_at > NOW() - make_interval(days => $2)
         GROUP BY f.kind ORDER BY fleets DESC",
    )
    .bind(&units)
    .bind(days)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let corporations = per_corporation(&pilots);
    let names = names_for(state, corporations.iter().map(|c| c.corporation_id)).await?;
    Ok(StatsView {
        unit: row,
        days,
        fleets,
        paps,
        active_pilots: pilots.iter().filter(|p| p.paps > 0).count() as i64,
        pilots,
        corporations,
        kinds,
        names,
    })
}

async fn stats(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Path(unit): Path<Uuid>,
    Query(q): Query<StatsQuery>,
) -> Result<Json<StatsView>, AdminError> {
    let days = stats_days(q.days)?;
    Ok(Json(load_stats(&state, &viewer, unit, days).await?))
}

fn csv_field(s: &str) -> String {
    let s = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{s}")
    } else {
        s.to_string()
    };
    format!("\"{}\"", s.replace('"', "\"\""))
}

async fn stats_csv(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(unit): Path<Uuid>,
    Query(q): Query<StatsQuery>,
) -> Result<Response, AdminError> {
    let days = stats_days(q.days)?;
    let page = load_stats(&state, &viewer, unit, days).await?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "fleets.stats_exported",
        "org_unit",
        unit,
        json!({ "unit": page.unit.name, "days": days, "pilots": page.pilots.len() }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    let mut out = String::from("main,main_id,corporation,paps,fleets,last_pap\n");
    for p in &page.pilots {
        let row = [
            csv_field(&p.main_name),
            p.main_id.to_string(),
            csv_field(page.names.get(&p.corporation_id).map_or("", String::as_str)),
            p.paps.to_string(),
            p.fleets.to_string(),
            p.last_pap
                .map(|d| d.format("%Y-%m-%d").to_string())
                .unwrap_or_default(),
        ];
        out.push_str(&row.join(","));
        out.push('\n');
    }
    let file = format!(
        "attachment; filename=\"paps-{}-{days}d.csv\"",
        page.unit
            .name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
    );
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (header::CONTENT_DISPOSITION, file),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        out,
    )
        .into_response())
}

// ---------------------------------------------------------------------------
// Tracking with EVE
// ---------------------------------------------------------------------------

pub async fn track_soon(db: &sqlx::PgPool) {
    if let Err(e) = esi_engine::worker::enqueue_if_idle(db, TRACK_QUEUE, "standard", 3).await {
        tracing::warn!(error = %e, "Could not queue a fleet tracking sweep");
    }
}

#[derive(Deserialize)]
struct CharacterFleet {
    fleet_id: i64,
}

#[derive(Deserialize)]
struct FleetMember {
    character_id: i64,
    ship_type_id: Option<i32>,
    solar_system_id: Option<i32>,
}

/// Reads the FC's fleet and records a PAP for everyone in it. Returns how many were new.
async fn track_one(state: &AppState, fleet: Uuid, fc: i64) -> Result<u64, String> {
    let db = &state.db;
    let (name, shares): (String, bool) = sqlx::query_as(
        "SELECT c.character_name,
                COALESCE(t.status IN ('valid', 'missing_scopes') AND $2 = ANY(t.granted_scopes), FALSE)
         FROM characters c LEFT JOIN esi_tokens t USING (character_id)
         WHERE c.character_id = $1",
    )
    .bind(fc)
    .bind(FLEET_SCOPE)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;
    if !shares {
        return Err(format!(
            "{name} doesn't share Fleet command. Share it from the fleet page, then track again."
        ));
    }
    let token = match tokens::access_token(state, fc).await {
        Ok(t) => t.token,
        Err(RefreshError::Transient(e)) => return Err(format!("Could not reach EVE: {e}")),
        Err(_) => {
            return Err(format!(
                "{name}'s EVE login stopped working. Sign in again."
            ));
        }
    };
    let mine: CharacterFleet =
        pilot::esi_get(state, &format!("/characters/{fc}/fleet"), Some(&token))
            .await
            .map_err(|e| match e {
                EsiError::ApiStatus(404, _) => format!("{name} isn't in a fleet in game."),
                other => pilot::describe(&other),
            })?;
    let members: Vec<FleetMember> = pilot::esi_get(
        state,
        &format!("/fleets/{}/members", mine.fleet_id),
        Some(&token),
    )
    .await
    .map_err(|e| match e {
        EsiError::ApiStatus(403 | 404, _) => format!(
            "EVE only lists a fleet's members to its boss. Make {name} the fleet boss in game."
        ),
        other => pilot::describe(&other),
    })?;
    let ids: Vec<i64> = members.iter().map(|m| m.character_id).collect();
    let ships: Vec<Option<i32>> = members.iter().map(|m| m.ship_type_id).collect();
    let systems: Vec<Option<i32>> = members.iter().map(|m| m.solar_system_id).collect();
    let added = sqlx::query(
        "INSERT INTO fleet_paps (fleet_id, character_id, ship_type_id, solar_system_id, source)
         SELECT $1, m.id, m.ship, m.sys, 'esi'
         FROM unnest($2::bigint[], $3::int[], $4::int[]) AS m(id, ship, sys)
         ON CONFLICT (fleet_id, character_id) DO NOTHING",
    )
    .bind(fleet)
    .bind(&ids)
    .bind(&ships)
    .bind(&systems)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?
    .rows_affected();
    sqlx::query("UPDATE fleets SET esi_fleet_id = $2 WHERE id = $1")
        .bind(fleet)
        .bind(mine.fleet_id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(added)
}

async fn note_tracked(db: &sqlx::PgPool, fleet: Uuid, err: Option<&str>) -> Result<(), String> {
    sqlx::query("UPDATE fleets SET tracked_at = NOW(), track_error = $2 WHERE id = $1")
        .bind(fleet)
        .bind(err)
        .execute(db)
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// POST /api/v1/fleets/{id}/record: read the FC's fleet now.
async fn record_now(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    let (fleet, r) = fleet_for(&state, &reach, id).await?;
    must_manage(r)?;
    if fleet.ended_at.is_some() {
        return Err(bad("This fleet has ended"));
    }
    let Some(fc) = fleet.fc_character_id else {
        return Err(bad("Pick the FC character first"));
    };
    let result = track_one(&state, id, fc).await;
    note_tracked(&state.db, id, result.as_ref().err().map(String::as_str))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    match result {
        Ok(added) => Ok(Json(json!({ "added": added }))),
        Err(e) => Err(bad(e)),
    }
}

#[derive(Debug, Default)]
pub struct SweepReport {
    pub tracked: usize,
    pub added: u64,
    pub failed: usize,
    pub stopped: u64,
    pub deleted: u64,
}

/// `ops.fleets.track`: reads tracked fleets, stops tracking that ran out, clears expired links
/// and deletes fleets older than a year.
pub async fn sweep(state: &AppState) -> Result<SweepReport, String> {
    let db = &state.db;
    let stopped = sqlx::query(
        "UPDATE fleets SET tracking_until = NULL,
             track_error = 'Tracking stopped after 12 hours. Track again to keep recording.'
         WHERE tracking_until IS NOT NULL AND tracking_until <= NOW() AND ended_at IS NULL",
    )
    .execute(db)
    .await
    .map_err(|e| e.to_string())?
    .rows_affected();
    let mut report = SweepReport {
        stopped,
        ..SweepReport::default()
    };
    sqlx::query(
        "UPDATE fleets SET link_hash = NULL, link_expires_at = NULL
         WHERE link_expires_at IS NOT NULL AND link_expires_at <= NOW()",
    )
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    report.deleted =
        sqlx::query("DELETE FROM fleets WHERE started_at < NOW() - make_interval(days => $1)")
            .bind(KEEP_DAYS)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?
            .rows_affected();
    let due: Vec<(Uuid, i64)> = sqlx::query_as(
        "SELECT id, fc_character_id FROM fleets
         WHERE ended_at IS NULL AND tracking_until > NOW() AND fc_character_id IS NOT NULL
           AND (tracked_at IS NULL OR tracked_at < NOW() - make_interval(secs => $1))
         ORDER BY tracked_at NULLS FIRST
         LIMIT 50",
    )
    .bind(TRACK_EVERY_SECS as f64)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    for (fleet, fc) in due {
        let result = track_one(state, fleet, fc).await;
        report.tracked += 1;
        match &result {
            Ok(n) => report.added += n,
            Err(_) => report.failed += 1,
        }
        note_tracked(db, fleet, result.as_ref().err().map(String::as_str)).await?;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    #[test]
    fn rights_follow_reach_and_creator() {
        let me = u(100);
        // Member of corp 1 and alliance 2, leads nothing, holds the fleet permission.
        let fc = reach(vec![u(1), u(2)], vec![], true, me);
        assert_eq!(
            rights(&fc, u(1), Some(me)),
            Rights {
                see: true,
                see_paps: true,
                manage: true,
                delete: false
            }
        );
        // Someone else's fleet in the same corp: seen, not managed.
        assert_eq!(
            rights(&fc, u(1), Some(u(101))),
            Rights {
                see: true,
                see_paps: false,
                manage: false,
                delete: false
            }
        );
        // A fleet elsewhere: not seen at all.
        assert!(!rights(&fc, u(9), Some(u(101))).see);
        // Without the permission the creator no longer manages their old fleet.
        let plain = reach(vec![u(1)], vec![], false, me);
        assert!(!rights(&plain, u(1), Some(me)).manage);
        // A leader manages and deletes anything posted for what they lead.
        let lead = reach(vec![u(1)], vec![u(1), u(3)], false, me);
        assert_eq!(
            rights(&lead, u(3), Some(u(101))),
            Rights {
                see: true,
                see_paps: true,
                manage: true,
                delete: true
            }
        );
    }

    #[test]
    fn inputs_are_checked() {
        assert!(clean_name("  ").is_err());
        assert_eq!(clean_name("  Home defense ").unwrap(), "Home defense");
        assert!(clean_name(&"x".repeat(101)).is_err());
        assert!(check_kind("roam").is_ok());
        assert!(check_kind("picnic").is_err());
        assert!(link_minutes(14).is_err());
        assert_eq!(link_minutes(60).unwrap(), 60);
        assert!(link_minutes(241).is_err());
        assert_eq!(stats_days(None).unwrap(), 30);
        assert!(stats_days(Some(7)).is_err());
    }

    #[test]
    fn link_codes_are_random_and_only_hashed() {
        let (a, ha) = new_link();
        let (b, _) = new_link();
        assert_ne!(a, b);
        assert_eq!(ha, link_hash(&a));
        assert_eq!(ha.len(), 32);
        assert!(a.len() >= 32);
    }

    #[test]
    fn corporations_add_up() {
        let p = |corp, paps| PilotStat {
            account_id: Uuid::nil(),
            main_id: 1,
            main_name: "x".into(),
            corporation_id: corp,
            paps,
            fleets: paps,
            last_pap: None,
        };
        let c = per_corporation(&[p(1, 3), p(1, 0), p(2, 5)]);
        assert_eq!(
            c.iter()
                .map(|c| (c.corporation_id, c.mains, c.active_mains, c.paps))
                .collect::<Vec<_>>(),
            vec![(2, 1, 1, 5), (1, 2, 1, 3)]
        );
    }
}
