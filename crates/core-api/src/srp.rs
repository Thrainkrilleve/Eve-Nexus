// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Ship replacement (migration 0040, docs/design/srp.md).
//!
//! - **Claims:** a pilot claims a loss of one of their own characters from the last
//!   [`WINDOW_DAYS`] days, from the losses Sovrel already reads (the *Kills* category) or a pasted
//!   ESI killmail link. One claim per killmail. A claim goes to one org unit: the fleet's, when
//!   one is linked, or a unit the pilot is a member of.
//! - **Approvers:** leaders of that unit or above, and members of it holding `ops.srp.approve`.
//!   Nobody decides their own claim (superadmins excepted).
//! - **Flow:** pending → approved (with a payout in ISK) or rejected (with a reason) → paid.
//!   ESI can't send ISK, so approvers pay in game and mark claims paid here; the CSV of approved
//!   claims is the payment list. A pilot can withdraw a pending claim.
//! - Every decision, payment and export is written to the audit log.

use crate::{
    AppState,
    admin::{AdminError, audit, bad, db_error, not_found},
    client_ip::ClientIp,
    org, pilot,
    session::{self, CurrentAccount},
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
    routing::{delete, get, post, put},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use uuid::Uuid;

pub const APPROVE: &str = "ops.srp.approve";
pub const WINDOW_DAYS: i64 = 30;
const MAX_NOTE: usize = 500;
/// 100 billion ISK: far above any sub-capital, low enough to catch a typo with extra zeros.
const MAX_PAYOUT: i64 = 100_000_000_000;
const STATUSES: [&str; 4] = ["pending", "approved", "rejected", "paid"];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/srp", post(create))
        .route("/srp/mine", get(mine))
        .route("/srp/queue", get(queue))
        .route("/srp/queue.csv", get(queue_csv))
        .route("/srp/paid", post(mark_paid))
        .route("/srp/{id}", delete(withdraw))
        .route("/srp/{id}/decision", put(decide))
}

// ---------------------------------------------------------------------------
// Who approves
// ---------------------------------------------------------------------------

struct Reach {
    members: BTreeSet<Uuid>,
    visible: BTreeSet<Uuid>,
    approvable: BTreeSet<Uuid>,
}

fn reach(members: Vec<Uuid>, led: Vec<Uuid>, approves: bool) -> Reach {
    Reach {
        visible: members.iter().chain(&led).copied().collect(),
        approvable: led
            .iter()
            .chain(if approves { members.iter() } else { [].iter() })
            .copied()
            .collect(),
        members: members.into_iter().collect(),
    }
}

async fn reach_of(state: &AppState, viewer: &CurrentAccount) -> Result<Reach, AdminError> {
    let members = org::member_chain(&state.db, viewer.account_id)
        .await
        .map_err(db_error)?;
    let led = org::led_units(&state.db, viewer.account_id, viewer.is_superadmin)
        .await
        .map_err(db_error)?;
    Ok(reach(members, led, viewer.has_permission(APPROVE)))
}

/// A claim the viewer may decide on: its unit is approvable, and it isn't their own.
/// 404 when the viewer can't approve for its unit.
async fn request_for(
    state: &AppState,
    viewer: &CurrentAccount,
    reach: &Reach,
    id: Uuid,
) -> Result<(String, Uuid), AdminError> {
    let row: Option<(Uuid, Uuid, String)> =
        sqlx::query_as("SELECT unit_id, account_id, status FROM srp_requests WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(db_error)?;
    let (unit, owner, status) = row
        .filter(|(u, _, _)| reach.approvable.contains(u))
        .ok_or_else(|| not_found("SRP claim"))?;
    if owner == viewer.account_id && !viewer.is_superadmin {
        return Err(bad("Someone else has to decide your own claim"));
    }
    Ok((status, unit))
}

// ---------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct ClaimRow {
    id: Uuid,
    unit_id: Uuid,
    unit_name: String,
    character_id: i64,
    character_name: Option<String>,
    main_name: Option<String>,
    killmail_id: i64,
    killmail_time: DateTime<Utc>,
    ship_type_id: i32,
    ship_name: Option<String>,
    system_name: Option<String>,
    /// Ship and items at CCP's average price when the killmail was read.
    value: Option<f64>,
    fleet_id: Option<Uuid>,
    fleet_name: Option<String>,
    /// The character has a PAP in the linked fleet.
    has_pap: bool,
    note: String,
    status: String,
    payout: Option<i64>,
    reason: String,
    decided_by_name: Option<String>,
    decided_at: Option<DateTime<Utc>>,
    paid_by_name: Option<String>,
    paid_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

/// One select list for claims; filters are added by the caller.
macro_rules! claim_select {
    () => {
        "SELECT r.id, r.unit_id, u.name AS unit_name, r.character_id, c.character_name,
                m.character_name AS main_name, r.killmail_id, k.killmail_time, k.ship_type_id,
                t.name AS ship_name, s.name AS system_name, k.value, r.fleet_id,
                f.name AS fleet_name,
                EXISTS (SELECT 1 FROM fleet_paps p
                        WHERE p.fleet_id = r.fleet_id AND p.character_id = r.character_id) AS has_pap,
                r.note, r.status, r.payout, r.reason,
                dm.character_name AS decided_by_name, r.decided_at,
                pm.character_name AS paid_by_name, r.paid_at, r.created_at
         FROM srp_requests r
         JOIN org_units u ON u.id = r.unit_id
         JOIN killmails k ON k.killmail_id = r.killmail_id
         LEFT JOIN characters c ON c.character_id = r.character_id
         LEFT JOIN characters m ON m.account_id = r.account_id AND m.is_main
         LEFT JOIN sde_types t ON t.type_id = k.ship_type_id
         LEFT JOIN sde_solar_systems s ON s.solar_system_id = k.solar_system_id
         LEFT JOIN fleets f ON f.id = r.fleet_id
         LEFT JOIN characters dm ON dm.account_id = r.decided_by AND dm.is_main
         LEFT JOIN characters pm ON pm.account_id = r.paid_by AND pm.is_main "
    };
}

// ---------------------------------------------------------------------------
// GET /api/v1/srp/mine
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct LossRow {
    killmail_id: i64,
    killmail_time: DateTime<Utc>,
    character_id: i64,
    character_name: String,
    ship_type_id: i32,
    ship_name: Option<String>,
    system_name: Option<String>,
    value: Option<f64>,
    /// A fleet the character has a PAP in around the time of the loss.
    suggested_fleet: Option<Uuid>,
}

#[derive(Serialize, sqlx::FromRow)]
struct UnitRow {
    id: Uuid,
    kind: String,
    name: String,
}

#[derive(Serialize, sqlx::FromRow)]
struct FleetRow {
    id: Uuid,
    name: String,
    unit_id: Uuid,
    started_at: DateTime<Utc>,
}

#[derive(Serialize)]
struct MineView {
    claims: Vec<ClaimRow>,
    /// Losses of the pilot's characters in the window that aren't claimed yet.
    losses: Vec<LossRow>,
    /// Units a claim can go to without a fleet: the ones the pilot is a member of.
    units: Vec<UnitRow>,
    /// Recent fleets the pilot can see, to link a claim to.
    fleets: Vec<FleetRow>,
    window_days: i64,
    /// Characters that don't share Kills: their losses only come in by link.
    without_kills: Vec<String>,
}

async fn mine(
    State(state): State<AppState>,
    viewer: CurrentAccount,
) -> Result<Json<MineView>, AdminError> {
    let reach = reach_of(&state, &viewer).await?;
    let claims: Vec<ClaimRow> = sqlx::query_as(concat!(
        claim_select!(),
        "WHERE r.account_id = $1 ORDER BY r.created_at DESC LIMIT 500"
    ))
    .bind(viewer.account_id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let losses: Vec<LossRow> = sqlx::query_as(
        "SELECT k.killmail_id, k.killmail_time, c.character_id, c.character_name, k.ship_type_id,
                t.name AS ship_name, s.name AS system_name, k.value,
                (SELECT f.id FROM fleets f JOIN fleet_paps p ON p.fleet_id = f.id
                 WHERE p.character_id = c.character_id
                   AND k.killmail_time BETWEEN f.started_at - INTERVAL '1 hour'
                       AND COALESCE(f.ended_at, f.started_at + INTERVAL '12 hours') + INTERVAL '1 hour'
                 ORDER BY f.started_at DESC LIMIT 1) AS suggested_fleet
         FROM characters c
         JOIN killmails k ON k.victim_character_id = c.character_id
         LEFT JOIN sde_types t ON t.type_id = k.ship_type_id
         LEFT JOIN sde_solar_systems s ON s.solar_system_id = k.solar_system_id
         WHERE c.account_id = $1
           AND k.killmail_time > NOW() - make_interval(days => $2::int)
           AND NOT EXISTS (SELECT 1 FROM srp_requests r WHERE r.killmail_id = k.killmail_id)
         ORDER BY k.killmail_time DESC LIMIT 200",
    )
    .bind(viewer.account_id)
    .bind(WINDOW_DAYS as i32)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let members: Vec<Uuid> = reach.members.iter().copied().collect();
    let units: Vec<UnitRow> = sqlx::query_as(
        "SELECT id, kind, name FROM org_units WHERE id = ANY($1)
         ORDER BY CASE kind WHEN 'corporation' THEN 0 WHEN 'alliance' THEN 1 ELSE 2 END, name",
    )
    .bind(&members)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let visible: Vec<Uuid> = reach.visible.iter().copied().collect();
    let fleets: Vec<FleetRow> = sqlx::query_as(
        "SELECT id, name, unit_id, started_at FROM fleets
         WHERE unit_id = ANY($1) AND started_at > NOW() - make_interval(days => $2::int)
         ORDER BY started_at DESC LIMIT 200",
    )
    .bind(&visible)
    .bind(WINDOW_DAYS as i32)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let without_kills: Vec<String> = sqlx::query_scalar(
        "SELECT c.character_name FROM characters c LEFT JOIN esi_tokens t USING (character_id)
         WHERE c.account_id = $1
           AND NOT COALESCE(t.status IN ('valid', 'missing_scopes')
                            AND 'esi-killmails.read_killmails.v1' = ANY(t.granted_scopes), FALSE)
         ORDER BY c.character_name",
    )
    .bind(viewer.account_id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(MineView {
        claims,
        losses,
        units,
        fleets,
        window_days: WINDOW_DAYS,
        without_kills,
    }))
}

// ---------------------------------------------------------------------------
// POST /api/v1/srp
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaimInput {
    #[serde(default)]
    killmail_id: Option<i64>,
    /// An ESI killmail link (…/killmails/{id}/{hash}/), for losses Sovrel hasn't read.
    #[serde(default)]
    link: Option<String>,
    #[serde(default)]
    fleet_id: Option<Uuid>,
    #[serde(default)]
    unit_id: Option<Uuid>,
    #[serde(default)]
    note: String,
}

/// The killmail ID and, when present, hash in a pasted link. Pure.
fn parse_link(link: &str) -> Option<(i64, Option<String>)> {
    let parts: Vec<&str> = link
        .trim()
        .split(['/', '?', '#'])
        .filter(|p| !p.is_empty())
        .collect();
    let at = parts
        .iter()
        .position(|p| p.len() >= 5 && p.chars().all(|c| c.is_ascii_digit()))?;
    let id: i64 = parts[at].parse().ok()?;
    let hash = parts
        .get(at + 1)
        .filter(|h| h.len() == 40 && h.chars().all(|c| c.is_ascii_hexdigit()))
        .map(|h| h.to_ascii_lowercase());
    Some((id, hash))
}

async fn create(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<ClaimInput>,
) -> Result<(StatusCode, Json<Value>), AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let note = input.note.trim().to_string();
    if note.chars().count() > MAX_NOTE {
        return Err(bad(format!(
            "The note is too long ({MAX_NOTE} characters at most)"
        )));
    }
    let killmail_id = match (input.killmail_id, input.link.as_deref()) {
        (Some(id), _) => id,
        (None, Some(link)) => {
            let (id, hash) =
                parse_link(link).ok_or_else(|| bad("That doesn't look like a killmail link"))?;
            let known: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM killmails WHERE killmail_id = $1)",
            )
            .bind(id)
            .fetch_one(&state.db)
            .await
            .map_err(db_error)?;
            if !known {
                let hash = hash.ok_or_else(|| {
                    bad("Sovrel hasn't read this loss. Paste the ESI link, which ends in the killmail's hash (in game: the killmail's Copy External Kill Link).")
                })?;
                pilot::fetch_killmail(&state, id, &hash)
                    .await
                    .map_err(|e| {
                        bad(format!(
                            "Could not read the killmail: {}",
                            pilot::describe(&e)
                        ))
                    })?;
            }
            id
        }
        (None, None) => return Err(bad("Pick a loss or paste a killmail link")),
    };

    // The loss must be one of the pilot's own characters, inside the window.
    let loss: Option<(i64, DateTime<Utc>)> = sqlx::query_as(
        "SELECT k.victim_character_id, k.killmail_time FROM killmails k
         JOIN characters c ON c.character_id = k.victim_character_id AND c.account_id = $2
         WHERE k.killmail_id = $1",
    )
    .bind(killmail_id)
    .bind(viewer.account_id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let (character, time) = loss.ok_or_else(|| bad("That loss isn't one of your characters'"))?;
    if time < Utc::now() - chrono::Duration::days(WINDOW_DAYS) {
        return Err(bad(format!("Losses can be claimed for {WINDOW_DAYS} days")));
    }

    let reach = reach_of(&state, &viewer).await?;
    let unit = match (input.fleet_id, input.unit_id) {
        (Some(fleet), _) => {
            let unit: Option<Uuid> = sqlx::query_scalar("SELECT unit_id FROM fleets WHERE id = $1")
                .bind(fleet)
                .fetch_optional(&state.db)
                .await
                .map_err(db_error)?;
            unit.filter(|u| reach.visible.contains(u))
                .ok_or_else(|| not_found("Fleet"))?
        }
        (None, Some(u)) if reach.members.contains(&u) => u,
        (None, Some(_)) => return Err(bad("Pick a corporation or alliance you are in")),
        (None, None) => return Err(bad("Pick a fleet, or who should pay")),
    };

    let mut tx = state.db.begin().await.map_err(db_error)?;
    let id: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO srp_requests (unit_id, account_id, character_id, killmail_id, fleet_id, note)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (killmail_id) DO NOTHING RETURNING id",
    )
    .bind(unit)
    .bind(viewer.account_id)
    .bind(character)
    .bind(killmail_id)
    .bind(input.fleet_id)
    .bind(&note)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let id = id.ok_or_else(|| bad("This loss is already claimed"))?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "srp.claimed",
        "srp_request",
        id,
        json!({ "killmail_id": killmail_id, "unit_id": unit, "fleet_id": input.fleet_id }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

// ---------------------------------------------------------------------------
// DELETE /api/v1/srp/{id}: the pilot withdraws a pending claim
// ---------------------------------------------------------------------------

async fn withdraw(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let row: Option<(String, i64)> = sqlx::query_as(
        "SELECT status, killmail_id FROM srp_requests WHERE id = $1 AND account_id = $2 FOR UPDATE",
    )
    .bind(id)
    .bind(viewer.account_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let (status, killmail) = row.ok_or_else(|| not_found("SRP claim"))?;
    if status != "pending" {
        return Err(bad("Only a pending claim can be withdrawn"));
    }
    sqlx::query("DELETE FROM srp_requests WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "srp.withdrawn",
        "srp_request",
        id,
        json!({ "killmail_id": killmail }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// GET /api/v1/srp/queue
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct QueueQuery {
    #[serde(default)]
    status: Option<String>,
}

#[derive(Serialize)]
struct QueueView {
    claims: Vec<ClaimRow>,
    /// Pending, approved-but-unpaid and paid-in-30-days totals across the approver's units.
    pending: i64,
    approved_count: i64,
    approved_isk: i64,
    paid_30d_isk: i64,
}

fn status_filter(q: &QueueQuery) -> Result<Option<&str>, AdminError> {
    match q.status.as_deref() {
        None | Some("") | Some("all") => Ok(None),
        Some(s) => STATUSES
            .iter()
            .find(|x| **x == s)
            .map(|x| Some(*x))
            .ok_or_else(|| bad("Unknown status")),
    }
}

async fn load_queue(
    state: &AppState,
    reach: &Reach,
    status: Option<&str>,
) -> Result<Vec<ClaimRow>, AdminError> {
    let units: Vec<Uuid> = reach.approvable.iter().copied().collect();
    sqlx::query_as(concat!(
        claim_select!(),
        "WHERE r.unit_id = ANY($1) AND ($2::text IS NULL OR r.status = $2)
         ORDER BY CASE r.status WHEN 'pending' THEN 0 WHEN 'approved' THEN 1 ELSE 2 END,
                  r.created_at DESC
         LIMIT 2000"
    ))
    .bind(&units)
    .bind(status)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)
}

async fn queue(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Query(q): Query<QueueQuery>,
) -> Result<Json<QueueView>, AdminError> {
    let reach = reach_of(&state, &viewer).await?;
    if reach.approvable.is_empty() {
        return Err(not_found("SRP queue"));
    }
    let claims = load_queue(&state, &reach, status_filter(&q)?).await?;
    let units: Vec<Uuid> = reach.approvable.iter().copied().collect();
    let (pending, approved_count, approved_isk, paid_30d_isk): (i64, i64, i64, i64) =
        sqlx::query_as(
            "SELECT COUNT(*) FILTER (WHERE status = 'pending'),
                    COUNT(*) FILTER (WHERE status = 'approved'),
                    COALESCE(SUM(payout) FILTER (WHERE status = 'approved'), 0)::bigint,
                    COALESCE(SUM(payout) FILTER (WHERE status = 'paid'
                                                 AND paid_at > NOW() - INTERVAL '30 days'), 0)::bigint
             FROM srp_requests WHERE unit_id = ANY($1)",
        )
        .bind(&units)
        .fetch_one(&state.db)
        .await
        .map_err(db_error)?;
    Ok(Json(QueueView {
        claims,
        pending,
        approved_count,
        approved_isk,
        paid_30d_isk,
    }))
}

fn csv_field(s: &str) -> String {
    // Spreadsheet formula injection: a leading =, +, - or @ is quoted with an apostrophe.
    let s = if s.starts_with(['=', '+', '-', '@']) {
        format!("'{s}")
    } else {
        s.to_string()
    };
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

async fn queue_csv(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Query(q): Query<QueueQuery>,
) -> Result<impl IntoResponse, AdminError> {
    let reach = reach_of(&state, &viewer).await?;
    if reach.approvable.is_empty() {
        return Err(not_found("SRP queue"));
    }
    let status = status_filter(&q)?;
    let claims = load_queue(&state, &reach, status).await?;
    let mut out = String::from(
        "status,main,character,character_id,ship,killmail_id,killmail_time,fleet,payout,unit\n",
    );
    for c in &claims {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{}\n",
            c.status,
            csv_field(c.main_name.as_deref().unwrap_or("")),
            csv_field(c.character_name.as_deref().unwrap_or("")),
            c.character_id,
            csv_field(c.ship_name.as_deref().unwrap_or("")),
            c.killmail_id,
            c.killmail_time.to_rfc3339(),
            csv_field(c.fleet_name.as_deref().unwrap_or("")),
            c.payout.map(|p| p.to_string()).unwrap_or_default(),
            csv_field(&c.unit_name),
        ));
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "srp.exported",
        "srp_queue",
        viewer.account_id,
        json!({ "status": status, "rows": claims.len() }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"srp.csv\"",
            ),
        ],
        out,
    ))
}

// ---------------------------------------------------------------------------
// PUT /api/v1/srp/{id}/decision
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionInput {
    approve: bool,
    #[serde(default)]
    payout: Option<i64>,
    #[serde(default)]
    reason: String,
}

/// Checks a decision. Pure.
fn check_decision(status: &str, d: &DecisionInput) -> Result<(), String> {
    if !matches!(status, "pending" | "approved" | "rejected") {
        return Err("A paid claim can't be changed".into());
    }
    if d.reason.trim().chars().count() > MAX_NOTE {
        return Err(format!(
            "The reason is too long ({MAX_NOTE} characters at most)"
        ));
    }
    if d.approve {
        match d.payout {
            Some(p) if p > 0 && p <= MAX_PAYOUT => Ok(()),
            Some(p) if p > MAX_PAYOUT => Err("That payout is far too high; check the zeros".into()),
            _ => Err("Give the payout in ISK".into()),
        }
    } else if d.reason.trim().is_empty() {
        Err("Say why it is rejected; the pilot sees it".into())
    } else {
        Ok(())
    }
}

async fn decide(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<DecisionInput>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    let (status, _) = request_for(&state, &viewer, &reach, id).await?;
    check_decision(&status, &input).map_err(bad)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let done = sqlx::query(
        "UPDATE srp_requests SET status = $2, payout = $3, reason = $4, decided_by = $5,
             decided_at = NOW()
         WHERE id = $1 AND status <> 'paid'",
    )
    .bind(id)
    .bind(if input.approve {
        "approved"
    } else {
        "rejected"
    })
    .bind(if input.approve { input.payout } else { None })
    .bind(input.reason.trim())
    .bind(viewer.account_id)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    if done.rows_affected() == 0 {
        return Err(bad("A paid claim can't be changed"));
    }
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        if input.approve {
            "srp.approved"
        } else {
            "srp.rejected"
        },
        "srp_request",
        id,
        json!({ "payout": input.payout.filter(|_| input.approve), "reason": input.reason.trim(), "was": status }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// POST /api/v1/srp/paid
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PaidInput {
    ids: Vec<Uuid>,
}

async fn mark_paid(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<PaidInput>,
) -> Result<Json<Value>, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let reach = reach_of(&state, &viewer).await?;
    if input.ids.is_empty() || input.ids.len() > 500 {
        return Err(bad("Pick between 1 and 500 claims"));
    }
    let units: Vec<Uuid> = reach.approvable.iter().copied().collect();
    let mut tx = state.db.begin().await.map_err(db_error)?;
    // Only approved claims in the approver's units, and never their own.
    let paid: Vec<(Uuid, i64)> = sqlx::query_as(
        "UPDATE srp_requests SET status = 'paid', paid_by = $3, paid_at = NOW()
         WHERE id = ANY($1) AND unit_id = ANY($2) AND status = 'approved'
           AND (account_id <> $3 OR $4)
         RETURNING id, payout",
    )
    .bind(&input.ids)
    .bind(&units)
    .bind(viewer.account_id)
    .bind(viewer.is_superadmin)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_error)?;
    for (id, payout) in &paid {
        audit(
            &mut tx,
            viewer.account_id,
            ip,
            "srp.paid",
            "srp_request",
            *id,
            json!({ "payout": payout }),
        )
        .await?;
    }
    tx.commit().await.map_err(db_error)?;
    Ok(Json(json!({
        "paid": paid.len(),
        "isk": paid.iter().map(|(_, p)| p).sum::<i64>(),
        "skipped": input.ids.len() - paid.len(),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn killmail_links_are_parsed() {
        let hash = "0123456789abcdef0123456789ABCDEF01234567";
        assert_eq!(
            parse_link(&format!(
                "https://esi.evetech.net/latest/killmails/128734561/{hash}/?datasource=tranquility"
            )),
            Some((128734561, Some(hash.to_ascii_lowercase())))
        );
        assert_eq!(
            parse_link("https://zkillboard.com/kill/128734561/"),
            Some((128734561, None))
        );
        assert_eq!(parse_link("128734561"), Some((128734561, None)));
        assert_eq!(parse_link("https://example.com/about"), None);
        // A short hash isn't taken for one.
        assert_eq!(
            parse_link("https://esi.evetech.net/killmails/128734561/abc/"),
            Some((128734561, None))
        );
    }

    #[test]
    fn decisions_are_checked() {
        let d = |approve, payout, reason: &str| DecisionInput {
            approve,
            payout,
            reason: reason.into(),
        };
        assert!(check_decision("pending", &d(true, Some(50_000_000), "")).is_ok());
        assert!(check_decision("approved", &d(true, Some(60_000_000), "raised")).is_ok());
        assert!(check_decision("rejected", &d(true, Some(1), "")).is_ok());
        assert!(check_decision("pending", &d(true, None, "")).is_err());
        assert!(check_decision("pending", &d(true, Some(0), "")).is_err());
        assert!(check_decision("pending", &d(true, Some(MAX_PAYOUT + 1), "")).is_err());
        assert!(check_decision("pending", &d(false, None, "  ")).is_err());
        assert!(check_decision("pending", &d(false, None, "not doctrine")).is_ok());
        assert!(check_decision("paid", &d(true, Some(1), "")).is_err());
        assert!(check_decision("pending", &d(false, None, &"x".repeat(501))).is_err());
    }

    #[test]
    fn approvers_follow_reach() {
        let u = |n| Uuid::from_u128(n);
        let r = reach(vec![u(1), u(2)], vec![u(3)], true);
        assert!(r.approvable.contains(&u(1)) && r.approvable.contains(&u(3)));
        let plain = reach(vec![u(1)], vec![], false);
        assert!(plain.approvable.is_empty() && plain.members.contains(&u(1)));
    }

    #[test]
    fn csv_fields_are_safe() {
        assert_eq!(csv_field("=HYPERLINK(1)"), "'=HYPERLINK(1)");
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("plain"), "plain");
    }
}
