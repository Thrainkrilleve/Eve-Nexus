// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Doctrines and fits (migration 0039, docs/design/doctrines.md).
//!
//! - **Reach:** a doctrine is posted for one org unit, like a timer. Members of that unit and of
//!   every unit under it see it; leaders of it or above see who can fly each fit. Everyone else
//!   gets 404.
//! - **Who manages:** pilots holding `ops.doctrines.manage` for their own units; leaders for the
//!   units they lead and everything below.
//! - **Fits** come from an EFT paste or from the manager's own saved fittings in game (the
//!   *Fittings* category). Names resolve against the SDE; nothing is saved when one doesn't.
//! - **Readiness:** the ship's and items' required skills, at the highest level any of them
//!   needs, against each character's active skill levels.
//! - **Ship stats** (`fitsim`, docs/design/fit-simulator.md): the fit simulated with all skills
//!   V and with each of the viewer's own characters' skills.
//! - **Save to my fittings** writes a fit to one of the viewer's characters in game.
//! - Creating, changing and deleting doctrines and fits are written to the audit log.

use crate::{
    AppState,
    admin::{AdminError, audit, bad, db_error, not_found},
    client_ip::ClientIp,
    fitsim, org, pilot,
    session::{self, CurrentAccount},
    tokens::{self, RefreshError},
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post, put},
};
use chrono::{DateTime, Utc};
use esi_engine::client::EsiError;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use uuid::Uuid;

pub const MANAGE: &str = "ops.doctrines.manage";
pub const READ_SCOPE: &str = "esi-fittings.read_fittings.v1";
pub const WRITE_SCOPE: &str = "esi-fittings.write_fittings.v1";
const SHIP_CATEGORY: i32 = 6;
const DRONE_CATEGORY: i32 = 18;
const FIGHTER_CATEGORY: i32 = 87;
const SUBSYSTEM_CATEGORY: i32 = 32;
const MAX_NAME: usize = 100;
const MAX_ROLE: usize = 50;
const MAX_DESCRIPTION: usize = 2000;
const MAX_EFT: usize = 20_000;
const MAX_FITS: i64 = 30;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/doctrines", get(list).post(create))
        .route("/doctrines/my-fittings", get(my_fittings))
        .route("/doctrines/augments", get(augments))
        .route("/doctrines/{id}", put(update).delete(remove))
        .route("/doctrines/{id}/fits", post(add_fit))
        .route(
            "/doctrines/fits/{fit}",
            get(fit_detail).put(update_fit).delete(remove_fit),
        )
        .route("/doctrines/fits/{fit}/pilots", get(fit_pilots))
        .route(
            "/doctrines/fits/{fit}/stats",
            get(fit_stats).post(fit_stats_with),
        )
        .route("/doctrines/fits/{fit}/save", post(save_to_game))
}

// ---------------------------------------------------------------------------
// EFT
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rack {
    Low,
    Med,
    High,
    Rig,
    Sub,
    /// `xN` lines: drones, fighters or cargo, decided by the item's category.
    Bay,
    /// A charge loaded in a module.
    Charge,
}

#[derive(Debug, PartialEq)]
struct Line {
    name: String,
    rack: Rack,
    quantity: i32,
}

#[derive(Debug, PartialEq)]
struct ParsedEft {
    ship: String,
    name: String,
    lines: Vec<Line>,
}

/// Parses EFT text. Pure, so it is unit-tested. Names are resolved later.
fn parse_eft(text: &str) -> Result<ParsedEft, String> {
    let mut rows = text.lines().map(str::trim).skip_while(|l| l.is_empty());
    let header = rows.next().ok_or("Paste a fit in EFT format")?;
    let inner = header
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .ok_or("The first line should look like [Ship, Fit name]")?;
    let (ship, name) = inner
        .split_once(',')
        .map(|(s, n)| (s.trim(), n.trim()))
        .unwrap_or((inner.trim(), ""));
    if ship.is_empty() {
        return Err("The first line should look like [Ship, Fit name]".into());
    }
    const RACKS: [Rack; 5] = [Rack::Low, Rack::Med, Rack::High, Rack::Rig, Rack::Sub];
    let mut section = 0usize;
    let mut in_section = false;
    let mut lines = Vec::new();
    for raw in rows {
        if raw.is_empty() {
            if in_section {
                section += 1;
                in_section = false;
            }
            continue;
        }
        in_section = true;
        if raw.starts_with("[Empty") {
            continue;
        }
        let line = raw.trim_end_matches("/OFFLINE").trim();
        // "Hammerhead II x5": drones, fighters, cargo.
        if let Some((item, qty)) = line.rsplit_once(" x")
            && let Ok(q) = qty.trim().parse::<i32>()
        {
            if q > 0 {
                lines.push(Line {
                    name: item.trim().to_string(),
                    rack: Rack::Bay,
                    quantity: q,
                });
            }
            continue;
        }
        let (module, charge) = match line.split_once(',') {
            Some((m, c)) => (m.trim(), Some(c.trim())),
            None => (line, None),
        };
        lines.push(Line {
            name: module.to_string(),
            rack: RACKS.get(section).copied().unwrap_or(Rack::Bay),
            quantity: 1,
        });
        if let Some(c) = charge.filter(|c| !c.is_empty()) {
            lines.push(Line {
                name: c.to_string(),
                rack: Rack::Charge,
                quantity: 1,
            });
        }
    }
    Ok(ParsedEft {
        ship: ship.to_string(),
        name: name.to_string(),
        lines,
    })
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FitItem {
    type_id: i32,
    flag: String,
    quantity: i32,
}

/// ESI slot flags for the parsed lines, given each line's type and category. Pure.
fn assign_flags(lines: &[(i32, i32, Rack, i32)]) -> Vec<FitItem> {
    let mut next: HashMap<&str, usize> = HashMap::new();
    let mut out: Vec<FitItem> = Vec::new();
    for &(type_id, category, rack, quantity) in lines {
        let slot = match rack {
            Rack::Low => Some("LoSlot"),
            Rack::Med => Some("MedSlot"),
            Rack::High => Some("HiSlot"),
            Rack::Rig => Some("RigSlot"),
            Rack::Sub if category == SUBSYSTEM_CATEGORY => Some("SubSystemSlot"),
            _ => None,
        };
        let flag = match slot {
            Some(s) => {
                let n = next.entry(s).or_default();
                let f = format!("{s}{n}");
                *n += 1;
                f
            }
            None if category == DRONE_CATEGORY => "DroneBay".into(),
            None if category == FIGHTER_CATEGORY => "FighterBay".into(),
            None => "Cargo".into(),
        };
        // Merge bay and cargo stacks of the same item.
        if slot.is_none()
            && let Some(e) = out
                .iter_mut()
                .find(|i| i.type_id == type_id && i.flag == flag)
        {
            e.quantity += quantity;
            continue;
        }
        out.push(FitItem {
            type_id,
            flag,
            quantity,
        });
    }
    out
}

/// EFT text for a fit read from the game. Pure.
fn to_eft(ship: &str, name: &str, items: &[(String, String, i32)]) -> String {
    let mut s = format!("[{ship}, {name}]\n");
    for (prefix, empty) in [
        ("LoSlot", Some("[Empty Low slot]")),
        ("MedSlot", Some("[Empty Med slot]")),
        ("HiSlot", Some("[Empty High slot]")),
        ("RigSlot", Some("[Empty Rig slot]")),
        ("SubSystemSlot", None),
    ] {
        let mut rack: Vec<&(String, String, i32)> = items
            .iter()
            .filter(|(_, f, _)| f.starts_with(prefix))
            .collect();
        rack.sort_by_key(|(_, f, _)| f[prefix.len()..].parse::<u32>().unwrap_or(99));
        match (rack.is_empty(), empty) {
            (true, None) => continue,
            // Keeps the section so the racks after it stay in place when pasted back.
            (true, Some(e)) => s.push_str(&format!("{e}\n")),
            _ => {
                for (n, _, _) in &rack {
                    s.push_str(n);
                    s.push('\n');
                }
            }
        }
        s.push('\n');
    }
    // One section per bay: EFT reads a section with anything but drones in it as cargo.
    for bay in ["DroneBay", "FighterBay", "Cargo"] {
        let mut any = false;
        for (n, _, q) in items.iter().filter(|(_, f, _)| f == bay) {
            s.push_str(&format!("{n} x{q}\n"));
            any = true;
        }
        if any {
            s.push('\n');
        }
    }
    s.trim_end().to_string()
}

#[derive(sqlx::FromRow)]
struct Resolved {
    lname: String,
    type_id: i32,
    category_id: i32,
}

/// Resolves a parsed fit against the SDE. Unknown names come back as a list.
async fn resolve(state: &AppState, eft: &ParsedEft) -> Result<(i32, Vec<FitItem>), AdminError> {
    let names: Vec<String> = std::iter::once(eft.ship.to_lowercase())
        .chain(eft.lines.iter().map(|l| l.name.to_lowercase()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let rows: Vec<Resolved> = sqlx::query_as(
        "SELECT DISTINCT ON (lower(t.name)) lower(t.name) AS lname, t.type_id, g.category_id
         FROM sde_types t JOIN sde_groups g ON g.group_id = t.group_id
         WHERE lower(t.name) = ANY($1)
         ORDER BY lower(t.name), t.published DESC, t.type_id",
    )
    .bind(&names)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let by: HashMap<&str, &Resolved> = rows.iter().map(|r| (r.lname.as_str(), r)).collect();
    let ship = by
        .get(eft.ship.to_lowercase().as_str())
        .filter(|r| r.category_id == SHIP_CATEGORY)
        .ok_or_else(|| bad(format!("'{}' isn't a ship EVE knows", eft.ship)))?;
    let unknown: Vec<&str> = eft
        .lines
        .iter()
        .filter(|l| !by.contains_key(l.name.to_lowercase().as_str()))
        .map(|l| l.name.as_str())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if !unknown.is_empty() {
        return Err(bad(format!(
            "EVE has no item called: {}. Check the spelling; nothing was saved.",
            unknown.join(", ")
        )));
    }
    let lines: Vec<(i32, i32, Rack, i32)> = eft
        .lines
        .iter()
        .map(|l| {
            let r = by[l.name.to_lowercase().as_str()];
            (r.type_id, r.category_id, l.rack, l.quantity)
        })
        .collect();
    Ok((ship.type_id, assign_flags(&lines)))
}

// ---------------------------------------------------------------------------
// Who sees and who manages
// ---------------------------------------------------------------------------

struct Reach {
    visible: BTreeSet<Uuid>,
    manageable: BTreeSet<Uuid>,
    led: BTreeSet<Uuid>,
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
    Reach {
        visible: members.iter().chain(&led).copied().collect(),
        manageable: led
            .iter()
            .chain(if manages { members.iter() } else { [].iter() })
            .copied()
            .collect(),
        led: led.into_iter().collect(),
    }
}

/// The doctrine's unit, if the viewer can see it; 404 otherwise.
async fn doctrine_unit(state: &AppState, reach: &Reach, id: Uuid) -> Result<Uuid, AdminError> {
    let unit: Option<Uuid> = sqlx::query_scalar("SELECT unit_id FROM doctrines WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await
        .map_err(db_error)?;
    unit.filter(|u| reach.visible.contains(u))
        .ok_or_else(|| not_found("Doctrine"))
}

/// The fit's doctrine and unit, if the viewer can see it; 404 otherwise.
async fn fit_unit(state: &AppState, reach: &Reach, fit: Uuid) -> Result<(Uuid, Uuid), AdminError> {
    let row: Option<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT d.id, d.unit_id FROM doctrine_fits f JOIN doctrines d ON d.id = f.doctrine_id
         WHERE f.id = $1",
    )
    .bind(fit)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    row.filter(|(_, u)| reach.visible.contains(u))
        .ok_or_else(|| not_found("Fit"))
}

fn must_manage(reach: &Reach, unit: Uuid) -> Result<(), AdminError> {
    if reach.manageable.contains(&unit) {
        Ok(())
    } else {
        Err(bad(
            "Only leaders of this page and pilots with doctrine rights can change it",
        ))
    }
}

fn clean(text: &str, max: usize, what: &str, required: bool) -> Result<String, AdminError> {
    let t = text.trim();
    if required && t.is_empty() {
        return Err(bad(format!("Give the {what} a name")));
    }
    if t.chars().count() > max {
        return Err(bad(format!(
            "The {what} is too long ({max} characters at most)"
        )));
    }
    Ok(t.to_string())
}

// ---------------------------------------------------------------------------
// GET /api/v1/doctrines
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct DoctrineRow {
    id: Uuid,
    unit_id: Uuid,
    unit_name: String,
    name: String,
    description: String,
    updated_at: DateTime<Utc>,
    updated_by_name: Option<String>,
    #[sqlx(skip)]
    can_manage: bool,
    #[sqlx(skip)]
    fits: Vec<FitRow>,
}

#[derive(Serialize, sqlx::FromRow, Clone)]
struct FitRow {
    id: Uuid,
    doctrine_id: Uuid,
    name: String,
    role: String,
    ship_type_id: i32,
    ship_name: Option<String>,
    eft: String,
    /// How many of the viewer's characters can fly it (of those that share skills).
    #[sqlx(skip)]
    my_ready: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct UnitRow {
    id: Uuid,
    kind: String,
    name: String,
    #[sqlx(skip)]
    can_manage: bool,
}

#[derive(Serialize)]
struct ListView {
    doctrines: Vec<DoctrineRow>,
    units: Vec<UnitRow>,
    /// The viewer's characters and whether each shares Fittings (import and save).
    characters: Vec<MyCharacter>,
}

#[derive(Serialize, sqlx::FromRow)]
struct MyCharacter {
    character_id: i64,
    character_name: String,
    is_main: bool,
    can_read: bool,
    can_write: bool,
}

async fn my_characters(state: &AppState, account: Uuid) -> Result<Vec<MyCharacter>, AdminError> {
    sqlx::query_as(
        "SELECT c.character_id, c.character_name, c.is_main,
                COALESCE(t.status IN ('valid', 'missing_scopes') AND $2 = ANY(t.granted_scopes), FALSE) AS can_read,
                COALESCE(t.status IN ('valid', 'missing_scopes') AND $3 = ANY(t.granted_scopes), FALSE) AS can_write
         FROM characters c LEFT JOIN esi_tokens t USING (character_id)
         WHERE c.account_id = $1 ORDER BY c.is_main DESC, c.character_name",
    )
    .bind(account)
    .bind(READ_SCOPE)
    .bind(WRITE_SCOPE)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)
}

/// Fit IDs the account has at least one character ready for.
async fn ready_counts(
    state: &AppState,
    account: Uuid,
    fits: &[Uuid],
) -> Result<HashMap<Uuid, i64>, AdminError> {
    let rows: Vec<(Uuid, i64)> = sqlx::query_as(
        "WITH req AS (
             SELECT f.id AS fit_id, r.skill_id, MAX(r.level) AS level
             FROM doctrine_fits f
             CROSS JOIN LATERAL (
                 SELECT f.ship_type_id AS type_id
                 UNION SELECT (i->>'type_id')::int FROM jsonb_array_elements(f.items) i) t
             JOIN sde_type_skills r ON r.type_id = t.type_id
             WHERE f.id = ANY($2)
             GROUP BY f.id, r.skill_id)
         SELECT f.id, COUNT(c.character_id)
         FROM doctrine_fits f
         JOIN characters c ON c.account_id = $1
         WHERE f.id = ANY($2)
           AND EXISTS (SELECT 1 FROM character_skills s WHERE s.character_id = c.character_id)
           AND NOT EXISTS (
               SELECT 1 FROM req
               LEFT JOIN character_skills s
                      ON s.character_id = c.character_id AND s.skill_id = req.skill_id
               WHERE req.fit_id = f.id AND COALESCE(s.active_level, 0) < req.level)
         GROUP BY f.id",
    )
    .bind(account)
    .bind(fits)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(rows.into_iter().collect())
}

async fn list(
    State(state): State<AppState>,
    viewer: CurrentAccount,
) -> Result<Json<ListView>, AdminError> {
    let reach = reach_of(&state, &viewer).await?;
    let visible: Vec<Uuid> = reach.visible.iter().copied().collect();
    let mut doctrines: Vec<DoctrineRow> = sqlx::query_as(
        "SELECT d.id, d.unit_id, u.name AS unit_name, d.name, d.description, d.updated_at,
                m.character_name AS updated_by_name
         FROM doctrines d JOIN org_units u ON u.id = d.unit_id
         LEFT JOIN characters m ON m.account_id = d.updated_by AND m.is_main
         WHERE d.unit_id = ANY($1)
         ORDER BY u.name, d.name",
    )
    .bind(&visible)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let ids: Vec<Uuid> = doctrines.iter().map(|d| d.id).collect();
    let fits: Vec<FitRow> = sqlx::query_as(
        "SELECT f.id, f.doctrine_id, f.name, f.role, f.ship_type_id, t.name AS ship_name, f.eft
         FROM doctrine_fits f LEFT JOIN sde_types t ON t.type_id = f.ship_type_id
         WHERE f.doctrine_id = ANY($1) ORDER BY f.created_at",
    )
    .bind(&ids)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let ready = ready_counts(
        &state,
        viewer.account_id,
        &fits.iter().map(|f| f.id).collect::<Vec<_>>(),
    )
    .await?;
    for d in &mut doctrines {
        d.can_manage = reach.manageable.contains(&d.unit_id);
        d.fits = fits
            .iter()
            .filter(|f| f.doctrine_id == d.id)
            .map(|f| FitRow {
                my_ready: ready.get(&f.id).copied().unwrap_or(0),
                ..f.clone()
            })
            .collect();
    }
    let wanted: Vec<Uuid> = reach.manageable.iter().copied().collect();
    let mut units: Vec<UnitRow> = sqlx::query_as(
        "SELECT id, kind, name FROM org_units WHERE id = ANY($1)
         ORDER BY CASE kind WHEN 'coalition' THEN 0 WHEN 'alliance' THEN 1 ELSE 2 END, name",
    )
    .bind(&wanted)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    for u in &mut units {
        u.can_manage = true;
    }
    Ok(Json(ListView {
        doctrines,
        units,
        characters: my_characters(&state, viewer.account_id).await?,
    }))
}

// ---------------------------------------------------------------------------
// Doctrines: create, update, delete
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DoctrineInput {
    #[serde(default)]
    unit_id: Option<Uuid>,
    name: String,
    #[serde(default)]
    description: String,
}

async fn create(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<DoctrineInput>,
) -> Result<(StatusCode, Json<Value>), AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    let unit = input.unit_id.ok_or_else(|| bad("Pick a page"))?;
    must_manage(&reach, unit)?;
    let name = clean(&input.name, MAX_NAME, "doctrine", true)?;
    let description = clean(&input.description, MAX_DESCRIPTION, "description", false)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO doctrines (unit_id, name, description, created_by, updated_by)
         VALUES ($1, $2, $3, $4, $4) RETURNING id",
    )
    .bind(unit)
    .bind(&name)
    .bind(&description)
    .bind(viewer.account_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "doctrines.created",
        "doctrine",
        id,
        json!({ "unit_id": unit, "name": name }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

async fn update(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<DoctrineInput>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    let unit = doctrine_unit(&state, &reach, id).await?;
    must_manage(&reach, unit)?;
    if let Some(to) = input.unit_id.filter(|u| *u != unit) {
        must_manage(&reach, to)?;
    }
    let name = clean(&input.name, MAX_NAME, "doctrine", true)?;
    let description = clean(&input.description, MAX_DESCRIPTION, "description", false)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query(
        "UPDATE doctrines SET unit_id = COALESCE($2, unit_id), name = $3, description = $4,
             updated_by = $5, updated_at = NOW()
         WHERE id = $1",
    )
    .bind(id)
    .bind(input.unit_id)
    .bind(&name)
    .bind(&description)
    .bind(viewer.account_id)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "doctrines.updated",
        "doctrine",
        id,
        json!({ "unit_id": input.unit_id.unwrap_or(unit), "name": name }),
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
    let unit = doctrine_unit(&state, &reach, id).await?;
    must_manage(&reach, unit)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let name: String = sqlx::query_scalar("DELETE FROM doctrines WHERE id = $1 RETURNING name")
        .bind(id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "doctrines.deleted",
        "doctrine",
        id,
        json!({ "unit_id": unit, "name": name }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Fits
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FitInput {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    role: String,
    eft: String,
}

struct CleanFit {
    name: String,
    role: String,
    eft: String,
    ship: i32,
    items: Vec<FitItem>,
}

async fn clean_fit(state: &AppState, input: &FitInput) -> Result<CleanFit, AdminError> {
    if input.eft.len() > MAX_EFT {
        return Err(bad("The fit is too long"));
    }
    let parsed = parse_eft(&input.eft).map_err(bad)?;
    let (ship, items) = resolve(state, &parsed).await?;
    let name = match input.name.as_deref().map(str::trim) {
        Some(n) if !n.is_empty() => n.to_string(),
        _ if !parsed.name.is_empty() => parsed.name.clone(),
        _ => parsed.ship.clone(),
    };
    Ok(CleanFit {
        name: clean(&name, MAX_NAME, "fit", true)?,
        role: clean(&input.role, MAX_ROLE, "role", false)?,
        eft: input.eft.trim().replace("\r\n", "\n"),
        ship,
        items,
    })
}

async fn add_fit(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<FitInput>,
) -> Result<(StatusCode, Json<Value>), AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    let unit = doctrine_unit(&state, &reach, id).await?;
    must_manage(&reach, unit)?;
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM doctrine_fits WHERE doctrine_id = $1")
            .bind(id)
            .fetch_one(&state.db)
            .await
            .map_err(db_error)?;
    if count >= MAX_FITS {
        return Err(bad(format!("A doctrine holds {MAX_FITS} fits at most")));
    }
    let f = clean_fit(&state, &input).await?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let fit: Uuid = sqlx::query_scalar(
        "INSERT INTO doctrine_fits (doctrine_id, name, role, ship_type_id, eft, items)
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
    )
    .bind(id)
    .bind(&f.name)
    .bind(&f.role)
    .bind(f.ship)
    .bind(&f.eft)
    .bind(json!(f.items))
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    sqlx::query("UPDATE doctrines SET updated_by = $2, updated_at = NOW() WHERE id = $1")
        .bind(id)
        .bind(viewer.account_id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "doctrines.fit_added",
        "doctrine",
        id,
        json!({ "fit_id": fit, "name": f.name, "ship_type_id": f.ship }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok((StatusCode::CREATED, Json(json!({ "id": fit }))))
}

async fn update_fit(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(fit): Path<Uuid>,
    Json(input): Json<FitInput>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    let (doctrine, unit) = fit_unit(&state, &reach, fit).await?;
    must_manage(&reach, unit)?;
    let f = clean_fit(&state, &input).await?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query(
        "UPDATE doctrine_fits SET name = $2, role = $3, ship_type_id = $4, eft = $5, items = $6,
             updated_at = NOW()
         WHERE id = $1",
    )
    .bind(fit)
    .bind(&f.name)
    .bind(&f.role)
    .bind(f.ship)
    .bind(&f.eft)
    .bind(json!(f.items))
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    sqlx::query("UPDATE doctrines SET updated_by = $2, updated_at = NOW() WHERE id = $1")
        .bind(doctrine)
        .bind(viewer.account_id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "doctrines.fit_updated",
        "doctrine",
        doctrine,
        json!({ "fit_id": fit, "name": f.name, "ship_type_id": f.ship }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_fit(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(fit): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    let (doctrine, unit) = fit_unit(&state, &reach, fit).await?;
    must_manage(&reach, unit)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let name: String = sqlx::query_scalar("DELETE FROM doctrine_fits WHERE id = $1 RETURNING name")
        .bind(fit)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "doctrines.fit_deleted",
        "doctrine",
        doctrine,
        json!({ "fit_id": fit, "name": name }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// GET /api/v1/doctrines/fits/{fit}: items, skills, the viewer's readiness
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct ItemView {
    type_id: i32,
    name: Option<String>,
    flag: String,
    quantity: i32,
}

#[derive(Serialize, sqlx::FromRow)]
struct SkillNeed {
    skill_id: i32,
    name: Option<String>,
    level: i16,
}

#[derive(Serialize)]
struct Readiness {
    character_id: i64,
    character_name: String,
    /// False when the character doesn't share Skills & clones: readiness unknown.
    shares_skills: bool,
    /// Skills below the level needed: (skill, have, need).
    missing: Vec<(i32, i16, i16)>,
}

#[derive(Serialize)]
struct FitDetail {
    fit: FitRow,
    items: Vec<ItemView>,
    skills: Vec<SkillNeed>,
    mine: Vec<Readiness>,
    can_manage: bool,
    /// Leaders of the doctrine's page see who can fly it.
    can_see_pilots: bool,
}

async fn fit_detail(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Path(fit): Path<Uuid>,
) -> Result<Json<FitDetail>, AdminError> {
    let reach = reach_of(&state, &viewer).await?;
    let (_, unit) = fit_unit(&state, &reach, fit).await?;
    let row: FitRow = sqlx::query_as(
        "SELECT f.id, f.doctrine_id, f.name, f.role, f.ship_type_id, t.name AS ship_name, f.eft
         FROM doctrine_fits f LEFT JOIN sde_types t ON t.type_id = f.ship_type_id
         WHERE f.id = $1",
    )
    .bind(fit)
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    let items: Vec<ItemView> = sqlx::query_as(
        "SELECT (i->>'type_id')::int AS type_id, t.name, i->>'flag' AS flag,
                (i->>'quantity')::int AS quantity
         FROM doctrine_fits f, jsonb_array_elements(f.items) i
         LEFT JOIN sde_types t ON t.type_id = (i->>'type_id')::int
         WHERE f.id = $1",
    )
    .bind(fit)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let skills: Vec<SkillNeed> = sqlx::query_as(
        "SELECT r.skill_id, s.name, MAX(r.level) AS level
         FROM doctrine_fits f
         CROSS JOIN LATERAL (
             SELECT f.ship_type_id AS type_id
             UNION SELECT (i->>'type_id')::int FROM jsonb_array_elements(f.items) i) t
         JOIN sde_type_skills r ON r.type_id = t.type_id
         LEFT JOIN sde_types s ON s.type_id = r.skill_id
         WHERE f.id = $1
         GROUP BY r.skill_id, s.name ORDER BY s.name",
    )
    .bind(fit)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let chars: Vec<(i64, String, bool)> = sqlx::query_as(
        "SELECT c.character_id, c.character_name,
                EXISTS (SELECT 1 FROM character_skills s WHERE s.character_id = c.character_id)
         FROM characters c WHERE c.account_id = $1 ORDER BY c.is_main DESC, c.character_name",
    )
    .bind(viewer.account_id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let ids: Vec<i64> = chars.iter().map(|c| c.0).collect();
    let skill_ids: Vec<i32> = skills.iter().map(|s| s.skill_id).collect();
    let have: Vec<(i64, i32, i16)> = sqlx::query_as(
        "SELECT character_id, skill_id, active_level FROM character_skills
         WHERE character_id = ANY($1) AND skill_id = ANY($2)",
    )
    .bind(&ids)
    .bind(&skill_ids)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let have: HashMap<(i64, i32), i16> = have.into_iter().map(|(c, s, l)| ((c, s), l)).collect();
    let mine = chars
        .into_iter()
        .map(|(id, name, shares)| Readiness {
            character_id: id,
            character_name: name,
            shares_skills: shares,
            missing: if shares {
                skills
                    .iter()
                    .filter_map(|s| {
                        let h = have.get(&(id, s.skill_id)).copied().unwrap_or(0);
                        (h < s.level).then_some((s.skill_id, h, s.level))
                    })
                    .collect()
            } else {
                vec![]
            },
        })
        .collect();
    Ok(Json(FitDetail {
        fit: row,
        items,
        skills,
        mine,
        can_manage: reach.manageable.contains(&unit),
        can_see_pilots: reach.led.contains(&unit),
    }))
}

// ---------------------------------------------------------------------------
// GET  /api/v1/doctrines/fits/{fit}/stats: the fit simulated (docs/design/fit-simulator.md)
// POST /api/v1/doctrines/fits/{fit}/stats: the same with modules, charges and drones as set
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct StatsProfile {
    /// None for "All skills V".
    character_id: Option<i64>,
    name: String,
    /// False when the character doesn't share Skills & clones: no stats.
    shares_skills: bool,
    /// The implants and boosters flown with: by default none for "All skills V" and a
    /// character's active clone for the character.
    augments: Vec<i32>,
    stats: Option<fitsim::Stats>,
}

#[derive(Serialize)]
struct StatsView {
    /// False until the simulator's data file has been fetched.
    available: bool,
    data_version: Option<String>,
    /// Set when the engine can't read the fit.
    error: Option<String>,
    lock_targets: [f64; 3],
    /// The modules and drone stacks as simulated; what POST takes settings for.
    items: Vec<fitsim::SimItem>,
    profiles: Vec<StatsProfile>,
}

#[derive(Deserialize)]
struct SimInput {
    /// Index-parallel to `StatsView::items`.
    items: Vec<fitsim::Setting>,
    /// Implants and boosters to fly a profile with instead of its own. Profiles left out
    /// keep theirs.
    #[serde(default)]
    augments: Vec<ProfileAugments>,
}

#[derive(Deserialize, Clone)]
struct ProfileAugments {
    /// None for "All skills V".
    character_id: Option<i64>,
    types: Vec<i32>,
}

#[derive(Serialize)]
struct AugmentsView {
    /// False until the simulator's data file has been fetched.
    available: bool,
    data_version: Option<String>,
    #[serde(flatten)]
    augments: Option<fitsim::Augments>,
}

// GET /api/v1/doctrines/augments: every implant and booster the fit page can pick, from the
// simulator's data. Game data only; the same for everyone signed in.
async fn augments(
    State(state): State<AppState>,
    _viewer: CurrentAccount,
) -> Result<Json<AugmentsView>, AdminError> {
    let engine = fitsim::engine(&state.db).await.map_err(db_error)?;
    Ok(Json(AugmentsView {
        available: engine.is_some(),
        data_version: engine.as_ref().map(|e| e.version.clone()),
        augments: engine.map(|e| e.augments().clone()),
    }))
}

async fn fit_stats(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Path(fit): Path<Uuid>,
) -> Result<Json<StatsView>, AdminError> {
    let reach = reach_of(&state, &viewer).await?;
    fit_unit(&state, &reach, fit).await?;
    simulate(&state, viewer.account_id, fit, None, vec![]).await
}

async fn fit_stats_with(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Path(fit): Path<Uuid>,
    Json(input): Json<SimInput>,
) -> Result<Json<StatsView>, AdminError> {
    // A battleship has fewer than 30 modules and drone stacks; this only stops abuse.
    if input.items.len() > 200
        || input.augments.len() > 100
        || input
            .augments
            .iter()
            .any(|a| a.types.len() > fitsim::MAX_AUGMENTS)
    {
        return Err(bad("Too many settings"));
    }
    let reach = reach_of(&state, &viewer).await?;
    fit_unit(&state, &reach, fit).await?;
    simulate(
        &state,
        viewer.account_id,
        fit,
        Some(input.items),
        input.augments,
    )
    .await
}

/// The stats of a fit the caller has checked the viewer may see, for "All skills V" and each
/// of the viewer's characters.
async fn simulate(
    state: &AppState,
    account_id: Uuid,
    fit: Uuid,
    settings: Option<Vec<fitsim::Setting>>,
    asked: Vec<ProfileAugments>,
) -> Result<Json<StatsView>, AdminError> {
    let mut view = StatsView {
        available: false,
        data_version: None,
        error: None,
        lock_targets: fitsim::LOCK_TARGETS,
        items: vec![],
        profiles: vec![],
    };
    let Some(engine) = fitsim::engine(&state.db).await.map_err(db_error)? else {
        return Ok(Json(view));
    };
    view.available = true;
    view.data_version = Some(engine.version.clone());
    let eft: String = sqlx::query_scalar("SELECT eft FROM doctrine_fits WHERE id = $1")
        .bind(fit)
        .fetch_one(&state.db)
        .await
        .map_err(db_error)?;
    let chars: Vec<(i64, String, bool)> = sqlx::query_as(
        "SELECT c.character_id, c.character_name,
                EXISTS (SELECT 1 FROM character_skills s WHERE s.character_id = c.character_id)
         FROM characters c WHERE c.account_id = $1 ORDER BY c.is_main DESC, c.character_name",
    )
    .bind(account_id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let ids: Vec<i64> = chars.iter().map(|c| c.0).collect();
    let rows: Vec<(i64, i32, i16)> = sqlx::query_as(
        "SELECT character_id, skill_id, active_level FROM character_skills
         WHERE character_id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let mut skills: HashMap<i64, BTreeMap<i32, u8>> = HashMap::new();
    for (c, s, l) in rows {
        skills.entry(c).or_default().insert(s, l.clamp(0, 5) as u8);
    }
    // The active clone's implants, stored with the skills (pilot.rs `skills_snapshot`).
    let clones: Vec<(i64, Option<serde_json::Value>)> = sqlx::query_as(
        "SELECT character_id, data -> 'implants' FROM character_snapshots
         WHERE character_id = ANY($1) AND section = 'skills'",
    )
    .bind(&ids)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let mut implants: HashMap<i64, Vec<i32>> = clones
        .into_iter()
        .filter_map(|(c, v)| Some((c, serde_json::from_value(v?).ok()?)))
        .collect();
    let asked = move |id: Option<i64>| {
        asked
            .iter()
            .rev()
            .find(|a| a.character_id == id)
            .map(|a| a.types.clone())
    };
    let mut wanted: HashMap<Option<i64>, Vec<i32>> = HashMap::new();
    wanted.insert(None, asked(None).unwrap_or_default());
    for &id in &ids {
        let own = implants.remove(&id).unwrap_or_default();
        wanted.insert(Some(id), asked(Some(id)).unwrap_or(own));
    }
    // A few milliseconds per profile; off the async threads all the same.
    type Outcome = (Option<String>, Vec<fitsim::SimItem>, Vec<StatsProfile>);
    let outcome = tokio::task::spawn_blocking(move || -> Result<Outcome, String> {
        let mut sim = match engine.simulation(&eft) {
            Ok(s) => s,
            Err(e) => {
                return Ok((
                    Some(format!("The simulator can't read this fit: {e}")),
                    vec![],
                    vec![],
                ));
            }
        };
        if let Some(settings) = settings {
            sim.apply(&settings)?;
        }
        let parsed = sim.fit();
        let augments_of =
            |id: Option<i64>| engine.clean_augments(wanted.get(&id).map_or(&[][..], |v| &v[..]));
        let all_v = augments_of(None);
        let mut out = vec![StatsProfile {
            character_id: None,
            name: "All skills V".into(),
            shares_skills: true,
            stats: Some(engine.stats_with(&parsed, &engine.all_skills_v(), &all_v)),
            augments: all_v,
        }];
        for (id, name, shares) in chars {
            // A character that doesn't share Skills & clones shows no implants either.
            let augments = if shares {
                augments_of(Some(id))
            } else {
                vec![]
            };
            let stats = shares.then(|| {
                engine.stats_with(
                    &parsed,
                    skills.get(&id).unwrap_or(&BTreeMap::new()),
                    &augments,
                )
            });
            out.push(StatsProfile {
                character_id: Some(id),
                name,
                shares_skills: shares,
                augments,
                stats,
            });
        }
        Ok((None, sim.items, out))
    })
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "fit simulation panicked");
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "The fit simulator failed".to_string(),
        )
    })?;
    let (error, items, profiles) = outcome.map_err(bad)?;
    view.error = error;
    view.items = items;
    view.profiles = profiles;
    Ok(Json(view))
}

// ---------------------------------------------------------------------------
// GET /api/v1/doctrines/fits/{fit}/pilots: leaders see who can fly it
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct PilotRow {
    character_id: i64,
    character_name: String,
    main_id: i64,
    main_name: String,
}

#[derive(Serialize)]
struct PilotsView {
    can_fly: Vec<PilotRow>,
    /// Member characters that share skills, and those that don't (readiness unknown).
    checked: i64,
    not_shared: i64,
}

async fn fit_pilots(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Path(fit): Path<Uuid>,
) -> Result<Json<PilotsView>, AdminError> {
    let reach = reach_of(&state, &viewer).await?;
    let (_, unit) = fit_unit(&state, &reach, fit).await?;
    if !reach.led.contains(&unit) {
        return Err(not_found("Fit"));
    }
    let led: Vec<Uuid> = reach.led.iter().copied().collect();
    // Members: accounts whose main sits in the doctrine's unit or below (what the viewer leads).
    let base = "WITH RECURSIVE down AS (
             SELECT id FROM org_units WHERE id = $2
             UNION SELECT u.id FROM org_units u JOIN down ON u.parent_id = down.id),
         units AS (SELECT id FROM down WHERE id = ANY($3)),
         members AS (
             SELECT c.character_id, c.character_name, m.character_id AS main_id,
                    m.character_name AS main_name,
                    EXISTS (SELECT 1 FROM character_skills s
                            WHERE s.character_id = c.character_id) AS shares
             FROM characters m JOIN characters c ON c.account_id = m.account_id
             WHERE m.is_main AND org_base_unit(m.corporation_id, m.alliance_id) IN (SELECT id FROM units)),
         req AS (
             SELECT r.skill_id, MAX(r.level) AS level
             FROM doctrine_fits f
             CROSS JOIN LATERAL (
                 SELECT f.ship_type_id AS type_id
                 UNION SELECT (i->>'type_id')::int FROM jsonb_array_elements(f.items) i) t
             JOIN sde_type_skills r ON r.type_id = t.type_id
             WHERE f.id = $1 GROUP BY r.skill_id) ";
    let can_fly: Vec<PilotRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{base}
         SELECT character_id, character_name, main_id, main_name FROM members mb
         WHERE mb.shares AND NOT EXISTS (
             SELECT 1 FROM req LEFT JOIN character_skills s
                    ON s.character_id = mb.character_id AND s.skill_id = req.skill_id
             WHERE COALESCE(s.active_level, 0) < req.level)
         ORDER BY main_name, character_name
         LIMIT 5000"
    )))
    .bind(fit)
    .bind(unit)
    .bind(&led)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let (checked, not_shared): (i64, i64) = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{base}
         SELECT COUNT(*) FILTER (WHERE shares), COUNT(*) FILTER (WHERE NOT shares) FROM members"
    )))
    .bind(fit)
    .bind(unit)
    .bind(&led)
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(PilotsView {
        can_fly,
        checked,
        not_shared,
    }))
}

// ---------------------------------------------------------------------------
// Fittings in game
// ---------------------------------------------------------------------------

/// The viewer's own character with the scope shared, and an access token for it.
async fn own_token(
    state: &AppState,
    account: Uuid,
    character: i64,
    scope: &str,
) -> Result<zeroize::Zeroizing<String>, AdminError> {
    let row: Option<(String, bool)> = sqlx::query_as(
        "SELECT c.character_name,
                COALESCE(t.status IN ('valid', 'missing_scopes') AND $3 = ANY(t.granted_scopes), FALSE)
         FROM characters c LEFT JOIN esi_tokens t USING (character_id)
         WHERE c.character_id = $1 AND c.account_id = $2",
    )
    .bind(character)
    .bind(account)
    .bind(scope)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let Some((name, shares)) = row else {
        return Err(bad("Pick one of your own characters"));
    };
    if !shares {
        return Err(bad(format!(
            "{name} doesn't share Fittings yet. Share it, then try again."
        )));
    }
    match tokens::access_token(state, character).await {
        Ok(t) => Ok(t.token),
        Err(RefreshError::Transient(e)) => Err(bad(format!("Could not reach EVE: {e}"))),
        Err(_) => Err(bad(format!(
            "{name}'s EVE login stopped working. Sign in with it again."
        ))),
    }
}

#[derive(Deserialize)]
struct CharacterQuery {
    character_id: i64,
}

#[derive(Deserialize)]
struct EsiFitting {
    name: String,
    ship_type_id: i32,
    items: Vec<FitItem>,
}

#[derive(Serialize)]
struct GameFitting {
    name: String,
    ship_name: String,
    eft: String,
}

/// GET /api/v1/doctrines/my-fittings?character_id=: the character's saved fittings, as EFT.
async fn my_fittings(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Query(q): Query<CharacterQuery>,
) -> Result<Json<Vec<GameFitting>>, AdminError> {
    let token = own_token(&state, viewer.account_id, q.character_id, READ_SCOPE).await?;
    let fits: Vec<EsiFitting> = pilot::esi_get(
        &state,
        &format!("/characters/{}/fittings", q.character_id),
        Some(&token),
    )
    .await
    .map_err(|e| bad(pilot::describe(&e)))?;
    let ids: Vec<i32> = fits
        .iter()
        .flat_map(|f| std::iter::once(f.ship_type_id).chain(f.items.iter().map(|i| i.type_id)))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let names: HashMap<i32, String> = sqlx::query_as::<_, (i32, String)>(
        "SELECT type_id, name FROM sde_types WHERE type_id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?
    .into_iter()
    .collect();
    let name_of = |id: i32| {
        names
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("Type {id}"))
    };
    let mut out: Vec<GameFitting> = fits
        .iter()
        .map(|f| {
            let items: Vec<(String, String, i32)> = f
                .items
                .iter()
                .map(|i| (name_of(i.type_id), i.flag.clone(), i.quantity))
                .collect();
            GameFitting {
                name: f.name.clone(),
                ship_name: name_of(f.ship_type_id),
                eft: to_eft(&name_of(f.ship_type_id), &f.name, &items),
            }
        })
        .collect();
    out.sort_by(|a, b| a.ship_name.cmp(&b.ship_name).then(a.name.cmp(&b.name)));
    Ok(Json(out))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveInput {
    character_id: i64,
}

/// POST /api/v1/doctrines/fits/{fit}/save: writes the fit to the character's saved fittings.
async fn save_to_game(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    headers: HeaderMap,
    Path(fit): Path<Uuid>,
    Json(input): Json<SaveInput>,
) -> Result<Json<Value>, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    fit_unit(&state, &reach, fit).await?;
    let (name, ship, items, doctrine): (String, i32, Value, String) = sqlx::query_as(
        "SELECT f.name, f.ship_type_id, f.items, d.name
         FROM doctrine_fits f JOIN doctrines d ON d.id = f.doctrine_id WHERE f.id = $1",
    )
    .bind(fit)
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    let items: Vec<FitItem> = serde_json::from_value(items)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let token = own_token(&state, viewer.account_id, input.character_id, WRITE_SCOPE).await?;
    // EVE limits a fitting's name to 50 characters and its description to 500.
    let body = json!({
        "name": name.chars().take(50).collect::<String>(),
        "description": format!("{doctrine} (from Sovrel)").chars().take(500).collect::<String>(),
        "ship_type_id": ship,
        "items": items,
    });
    let res: Value = state
        .esi
        .post_json(
            &format!("/characters/{}/fittings", input.character_id),
            &body,
            Some(&token),
        )
        .await
        .map_err(|e| match e {
            EsiError::ApiStatus(400, b) if b.contains("limit") => {
                bad("EVE's saved fittings are full. Delete one in game, then try again.")
            }
            EsiError::TokenInvalid => bad("EVE refused: share Fittings again for this character."),
            other => bad(pilot::describe(&other)),
        })?;
    Ok(Json(json!({ "fitting_id": res.get("fitting_id") })))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEROX: &str = "[Ferox, Fleet Ferox]
Damage Control II
Magnetic Field Stabilizer II
[Empty Low slot]

50MN Microwarpdrive II
Large Shield Extender II

250mm Railgun II, Spike L
250mm Railgun II, Spike L /OFFLINE

Medium Core Defense Field Extender I


Hammerhead II x5
Spike L x2000
";

    #[test]
    fn eft_is_parsed_by_section() {
        let p = parse_eft(FEROX).unwrap();
        assert_eq!((p.ship.as_str(), p.name.as_str()), ("Ferox", "Fleet Ferox"));
        let racks: Vec<(&str, Rack, i32)> = p
            .lines
            .iter()
            .map(|l| (l.name.as_str(), l.rack, l.quantity))
            .collect();
        assert_eq!(
            racks,
            vec![
                ("Damage Control II", Rack::Low, 1),
                ("Magnetic Field Stabilizer II", Rack::Low, 1),
                ("50MN Microwarpdrive II", Rack::Med, 1),
                ("Large Shield Extender II", Rack::Med, 1),
                ("250mm Railgun II", Rack::High, 1),
                ("Spike L", Rack::Charge, 1),
                ("250mm Railgun II", Rack::High, 1),
                ("Spike L", Rack::Charge, 1),
                ("Medium Core Defense Field Extender I", Rack::Rig, 1),
                ("Hammerhead II", Rack::Bay, 5),
                ("Spike L", Rack::Bay, 2000),
            ]
        );
    }

    #[test]
    fn bad_eft_is_refused() {
        assert!(parse_eft("").is_err());
        assert!(parse_eft("Ferox\nDamage Control II").is_err());
        assert!(parse_eft("[, name]").is_err());
        assert_eq!(parse_eft("[Rifter]").unwrap().name, "");
    }

    #[test]
    fn flags_follow_racks_and_categories() {
        let items = assign_flags(&[
            (1, 7, Rack::Low, 1),
            (1, 7, Rack::Low, 1),
            (2, 7, Rack::High, 1),
            (3, 8, Rack::Charge, 1),
            (3, 8, Rack::Charge, 1),
            (4, 32, Rack::Sub, 1),
            (5, 7, Rack::Sub, 1),
            (6, 18, Rack::Bay, 5),
            (7, 87, Rack::Bay, 9),
            (3, 8, Rack::Bay, 100),
        ]);
        let flags: Vec<(i32, &str, i32)> = items
            .iter()
            .map(|i| (i.type_id, i.flag.as_str(), i.quantity))
            .collect();
        assert_eq!(
            flags,
            vec![
                (1, "LoSlot0", 1),
                (1, "LoSlot1", 1),
                (2, "HiSlot0", 1),
                (3, "Cargo", 102),
                (4, "SubSystemSlot0", 1),
                (5, "Cargo", 1),
                (6, "DroneBay", 5),
                (7, "FighterBay", 9),
            ]
        );
    }

    #[test]
    fn game_fittings_become_eft() {
        let items = vec![
            ("Hammerhead II".to_string(), "DroneBay".to_string(), 5),
            ("250mm Railgun II".to_string(), "HiSlot1".to_string(), 1),
            ("Damage Control II".to_string(), "LoSlot0".to_string(), 1),
            ("250mm Railgun II".to_string(), "HiSlot0".to_string(), 1),
            ("Antimatter Charge M".to_string(), "Cargo".to_string(), 500),
            ("Hobgoblin II".to_string(), "DroneBay".to_string(), 2),
        ];
        let eft = to_eft("Ferox", "Fleet", &items);
        assert_eq!(
            eft,
            "[Ferox, Fleet]
Damage Control II

[Empty Med slot]

250mm Railgun II
250mm Railgun II

[Empty Rig slot]

Hammerhead II x5
Hobgoblin II x2

Antimatter Charge M x500"
        );
        // Pasted back, every item lands in the same rack.
        let racks: Vec<Rack> = parse_eft(&eft)
            .unwrap()
            .lines
            .iter()
            .map(|l| l.rack)
            .collect();
        assert_eq!(
            racks,
            vec![
                Rack::Low,
                Rack::High,
                Rack::High,
                Rack::Bay,
                Rack::Bay,
                Rack::Bay
            ]
        );
    }

    #[test]
    fn reach_gives_managers_their_own_units() {
        let u = |n| Uuid::from_u128(n);
        let r = reach(vec![u(1), u(2)], vec![u(3)], true);
        assert!(r.manageable.contains(&u(1)) && r.manageable.contains(&u(3)));
        let plain = reach(vec![u(1)], vec![], false);
        assert!(plain.visible.contains(&u(1)) && plain.manageable.is_empty());
    }
}
