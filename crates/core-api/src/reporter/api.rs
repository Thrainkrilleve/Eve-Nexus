// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! HTTP endpoints for the background checks.
//!
//! - **Reports** (`/accounts/{id}/report`, `/accounts/{id}/findings`): superadmins, holders of
//!   `hr.audit.view` (any account, applicants included) and leaders of the account's unit.
//!   Never the account's own pilot: the report would show how the checks work. Every view is in
//!   the audit log.
//! - **Review** (`/reporter/findings/{id}/status`): mark a finding expected or dismissed (it
//!   leaves the report) or new again. Same people as reports.
//! - **Blacklist** (`/accounts/{id}/blacklist`, `/blacklist`): `blacklist.manage`. Reasons are
//!   shown only up to the viewer's restriction level.
//! - **Settings** (`/reporter/...`): `reporter.manage`: thresholds, lists, report rules,
//!   alerts, the alliance sheet.
//! - **HR** (`/hr/applicants`): accounts in no State or the default State, with their report in
//!   brief. `hr.audit.view` to read, `hr.applications.act` to claim, approve or reject.

use super::{
    BLACKLIST_PERMISSION, Config, DEFAULT_THRESHOLDS, MANAGE_PERMISSION, RUN_QUEUE, alerts,
    blacklist::{self, ENTRY_COLS, Entry, redact, viewer_restriction},
    load_config,
    report::{self, STORED_SELECT, Stored},
    save_config, set_webhook, webhook,
};
use crate::{
    AppState,
    account::{access, best_post, blacklist_protected, strictly_outranks},
    admin::{AdminError, audit, bad, conflict, db_error, not_found},
    client_ip::ClientIp,
    session::{self, CurrentAccount},
    state_engine,
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{delete, get, post, put},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

const HR_VIEW: &str = "hr.audit.view";
const HR_ACT: &str = "hr.applications.act";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/accounts/{id}/report", get(view_report))
        .route("/accounts/{id}/findings", get(list_findings))
        .route(
            "/accounts/{id}/blacklist",
            post(blacklist_account).delete(lift_account),
        )
        .route("/reporter/findings/{id}/status", post(set_status))
        .route("/reporter/settings", get(settings).put(save_settings))
        .route("/reporter/webhook", put(save_webhook))
        .route("/reporter/actions/{action}", post(action))
        .route("/reporter/lists", get(lists).post(add_list_entry))
        .route("/reporter/lists/{id}", delete(remove_list_entry))
        .route("/reporter/patterns/{key}", put(save_pattern))
        .route("/blacklist", get(list_blacklist).post(add_blacklist_entry))
        .route("/blacklist/{id}", delete(remove_blacklist_entry))
        .route("/hr/applicants", get(applicants))
        .route("/hr/applicants/{id}", post(review_applicant))
}

fn require(viewer: &CurrentAccount, code: &str) -> Result<(), AdminError> {
    if viewer.has_permission(code) {
        Ok(())
    } else {
        Err((StatusCode::FORBIDDEN, "Missing required permission".into()))
    }
}

fn same_origin(state: &AppState, headers: &HeaderMap) -> Result<(), AdminError> {
    session::require_same_origin(headers, &state.config.public_origin())
}

/// Missing account, no access, a report on yourself, and a report on a superadmin all answer
/// the same 404, so the body cannot be used to probe which accounts exist.
const REPORT_MISSING: &str = "Report";

/// Who may read an account's report. Superadmins read anyone. HR reads anyone who is not a
/// superadmin. A leader reads people in their unit who do not outrank them. Never the pilot.
/// Returns how the viewer got access, for the audit log.
pub(crate) async fn report_access(
    db: &sqlx::PgPool,
    viewer: &CurrentAccount,
    account: Uuid,
) -> Result<String, AdminError> {
    let target_super: Option<bool> =
        sqlx::query_scalar("SELECT is_superadmin FROM accounts WHERE id = $1")
            .bind(account)
            .fetch_optional(db)
            .await
            .map_err(db_error)?;
    let Some(target_super) = target_super else {
        return Err(not_found(REPORT_MISSING));
    };
    if viewer.is_superadmin {
        return Ok("superadmin".into());
    }
    if account == viewer.account_id || target_super {
        return Err(not_found(REPORT_MISSING));
    }
    if viewer.has_permission(HR_VIEW) {
        // HR's global path is applicants and other accounts still in the default state.
        // In-org reports stay on the leadership rank rule below.
        let in_default: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                SELECT 1 FROM accounts a
                LEFT JOIN states s ON s.id = a.state_id
                WHERE a.id = $1 AND (a.state_id IS NULL OR s.is_default)
             )",
        )
        .bind(account)
        .fetch_one(db)
        .await
        .map_err(db_error)?;
        if in_default {
            return Ok("HR".into());
        }
    }
    let unit = match access(db, viewer, account).await {
        Ok(Some(unit)) => unit,
        Ok(None) | Err(_) => return Err(not_found(REPORT_MISSING)),
    };
    let viewer_post = best_post(db, viewer.account_id).await.map_err(db_error)?;
    let target_post = best_post(db, account).await.map_err(db_error)?;
    if strictly_outranks(viewer_post, target_post) {
        return Err(not_found(REPORT_MISSING));
    }
    Ok(unit)
}

/// A report window is at least a day and at most a year. Missing or non-finite means the
/// configured default.
pub(crate) fn clamp_window(days: Option<f64>) -> Option<f64> {
    days.filter(|d| d.is_finite()).map(|d| d.clamp(1.0, 365.0))
}

// ---------------------------------------------------------------------------
// Reports and findings
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct ReportQuery {
    window_days: Option<f64>,
}

#[derive(Serialize)]
struct ReportView {
    report: report::Report,
    blacklisted_at: Option<DateTime<Utc>>,
    can_blacklist: bool,
    /// Expected and dismissed are HR or superadmin only. Leaders can read, not decide.
    can_review: bool,
    last_run_at: Option<DateTime<Utc>>,
    review: Option<Review>,
}

#[derive(Serialize, sqlx::FromRow)]
struct Review {
    status: String,
    claimed_by: Option<String>,
    note: String,
    updated_at: DateTime<Utc>,
}

async fn review_of(state: &AppState, account: Uuid) -> Result<Option<Review>, AdminError> {
    sqlx::query_as(
        "SELECT r.status,
                (SELECT character_name FROM characters c WHERE c.account_id = r.claimed_by
                 ORDER BY c.is_main DESC LIMIT 1) AS claimed_by,
                r.note, r.updated_at
         FROM hr_reviews r WHERE r.account_id = $1",
    )
    .bind(account)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)
}

async fn log_view(
    state: &AppState,
    viewer: &CurrentAccount,
    ip: Option<std::net::IpAddr>,
    account: Uuid,
    what: &str,
    via: &str,
) -> Result<(), AdminError> {
    // One entry per viewer, account and kind of view every 10 minutes.
    let recent: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM audit_logs WHERE actor_account_id = $1
             AND action = $2 AND target_id = $3
             AND created_at > NOW() - INTERVAL '10 minutes')",
    )
    .bind(viewer.account_id)
    .bind(what)
    .bind(account.to_string())
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    if recent {
        return Ok(());
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        what,
        "account",
        account,
        json!({ "via": via }),
    )
    .await?;
    tx.commit().await.map_err(db_error)
}

async fn view_report(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
    Query(q): Query<ReportQuery>,
) -> Result<Json<ReportView>, AdminError> {
    let via = report_access(&state.db, &viewer, id).await?;
    let config = load_config(&state.db).await.map_err(db_error)?;
    let window = clamp_window(q.window_days);
    let mut r = report::build(&state.db, &config, id, window)
        .await
        .map_err(db_error)?;
    let level = viewer_restriction(&viewer);
    for item in r.items.iter_mut().chain(r.background.iter_mut()) {
        item.blacklist = std::mem::take(&mut item.blacklist)
            .into_iter()
            .map(|e| redact(e, level))
            .collect();
    }
    redact_other_accounts(&state, &viewer, &mut r).await?;
    log_view(&state, &viewer, ip, id, "reporter.report_viewed", &via).await?;
    let blacklisted_at: Option<DateTime<Utc>> =
        sqlx::query_scalar("SELECT blacklisted_at FROM accounts WHERE id = $1")
            .bind(id)
            .fetch_one(&state.db)
            .await
            .map_err(db_error)?;
    Ok(Json(ReportView {
        report: r,
        blacklisted_at,
        can_blacklist: viewer.has_permission(BLACKLIST_PERMISSION) && id != viewer.account_id,
        can_review: viewer.is_superadmin || viewer.has_permission(HR_VIEW),
        last_run_at: config.last_run_at,
        review: review_of(&state, id).await?,
    }))
}

#[derive(Deserialize)]
struct FindingsQuery {
    /// new | expected | dismissed | all
    status: Option<String>,
    check: Option<String>,
}

/// The raw findings behind a report, with their evidence. Player-written text in the evidence
/// (donation reasons, contract titles) is data: the page escapes it.
async fn list_findings(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
    Query(q): Query<FindingsQuery>,
) -> Result<Json<Vec<Stored>>, AdminError> {
    let via = report_access(&state.db, &viewer, id).await?;
    let status = q.status.unwrap_or_else(|| "all".into());
    let rows: Vec<Stored> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{STORED_SELECT}
         WHERE f.account_id = $1 AND ($2 = 'all' OR f.status = $2)
           AND ($3::text IS NULL OR f.check_name = $3)
         ORDER BY f.severity DESC, f.last_seen DESC LIMIT 1000"
    )))
    .bind(id)
    .bind(&status)
    .bind(q.check)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    log_view(&state, &viewer, ip, id, "reporter.findings_viewed", &via).await?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
struct StatusInput {
    status: String,
    #[serde(default)]
    note: String,
}

async fn set_status(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(input): Json<StatusInput>,
) -> Result<StatusCode, AdminError> {
    same_origin(&state, &headers)?;
    if !["new", "expected", "dismissed"].contains(&input.status.as_str()) {
        return Err(bad("Status must be new, expected or dismissed"));
    }
    let note = input.note.trim();
    if note.chars().count() > 500 {
        return Err(bad("Keep the note under 500 characters"));
    }
    // A dismissal is global: it leaves everyone's report. Only HR or a superadmin may do that.
    if !viewer.is_superadmin && !viewer.has_permission(HR_VIEW) {
        return Err((
            StatusCode::FORBIDDEN,
            "Only HR or a superadmin can change a finding".into(),
        ));
    }
    let row: Option<(Uuid, String, String)> = sqlx::query_as(
        "SELECT account_id, status, status_note FROM reporter_findings WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let Some((account, old_status, old_note)) = row else {
        return Err(not_found("Finding"));
    };
    report_access(&state.db, &viewer, account).await?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let updated = sqlx::query(
        "UPDATE reporter_findings SET status = $2, status_note = $3, status_changed_by = $4,
                status_changed_at = NOW()
         WHERE id = $1 AND status = $5",
    )
    .bind(id)
    .bind(&input.status)
    .bind(note)
    .bind(viewer.account_id)
    .bind(&old_status)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?
    .rows_affected();
    if updated == 0 {
        return Err(conflict("That finding was changed by someone else"));
    }
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "reporter.finding_status",
        "account",
        account,
        json!({
            "finding": id,
            "from_status": old_status,
            "status": input.status,
            "from_note": old_note,
            "note": note,
        }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    refresh_summary(&state, account).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Rebuilds one account's summary after a change, so Members shows it at once.
pub(crate) async fn refresh_summary(state: &AppState, account: Uuid) {
    let Ok(config) = load_config(&state.db).await else {
        return;
    };
    if let Ok(r) = report::build(&state.db, &config, account, None).await {
        let _ = report::save_summary(&state.db, account, &r).await;
    }
}

/// A linked-account sentence names the other account's main and links to it. Drop both when
/// this viewer could not open that report (another unit, or someone above them).
async fn redact_other_accounts(
    state: &AppState,
    viewer: &CurrentAccount,
    report: &mut report::Report,
) -> Result<(), AdminError> {
    if viewer.is_superadmin {
        return Ok(());
    }
    let mut ids = Vec::new();
    for item in report.items.iter().chain(report.background.iter()) {
        for entity in item.entities.values() {
            if let Some(id) = entity.account_id {
                ids.push(id);
            }
        }
    }
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Ok(());
    }
    let mains: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT account_id, character_name FROM characters
         WHERE account_id = ANY($1) AND is_main",
    )
    .bind(&ids)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let mut hidden: Vec<String> = Vec::new();
    let mut hidden_ids = Vec::new();
    for (id, name) in mains {
        if report_access(&state.db, viewer, id).await.is_err() {
            hidden_ids.push(id);
            if !name.is_empty() {
                hidden.push(name);
            }
        }
    }
    if hidden_ids.is_empty() {
        return Ok(());
    }
    hidden.sort_by_key(|n| std::cmp::Reverse(n.len()));
    let scrub = |text: &mut String| {
        for name in &hidden {
            *text = text.replace(name, "another account");
        }
    };
    for item in report.items.iter_mut().chain(report.background.iter_mut()) {
        scrub(&mut item.text);
        scrub(&mut item.ask);
        scrub(&mut item.clears);
        for name in item.names.iter_mut() {
            scrub(name);
        }
        for entity in item.entities.values_mut() {
            if entity.account_id.is_some_and(|id| hidden_ids.contains(&id)) {
                entity.account_id = None;
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Blacklisting accounts
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct BlacklistInput {
    reason: String,
    #[serde(default)]
    restriction: i16,
}

async fn actor_name(state: &AppState, account: Uuid) -> String {
    sqlx::query_scalar(
        "SELECT character_name FROM characters WHERE account_id = $1
         ORDER BY is_main DESC, character_name LIMIT 1",
    )
    .bind(account)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten()
    .unwrap_or_else(|| "Nexus".into())
}

async fn blacklist_account(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<BlacklistInput>,
) -> Result<StatusCode, AdminError> {
    same_origin(&state, &headers)?;
    require(&viewer, BLACKLIST_PERMISSION)?;
    crate::mfa::require_step_up(&state, &viewer, crate::mfa::Level::Any, "blacklist.add").await?;
    if id == viewer.account_id {
        return Err(bad("You can't blacklist your own account"));
    }
    let reason = input.reason.trim();
    if reason.is_empty() || reason.chars().count() > 2000 {
        return Err(bad("Give a reason (up to 2000 characters)"));
    }
    if !(0..=2).contains(&input.restriction) {
        return Err(bad("Restriction must be 0, 1 or 2"));
    }
    if input.restriction > viewer_restriction(&viewer) {
        return Err(bad(
            "You can't add a reason you wouldn't be allowed to read",
        ));
    }
    let target: Option<bool> =
        sqlx::query_scalar("SELECT is_superadmin FROM accounts WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(db_error)?;
    match target {
        None => return Err(not_found("Account")),
        Some(true) => return Err(bad("A superadmin account can't be blacklisted")),
        Some(false) => {}
    }
    if !viewer.is_superadmin {
        let actor_post = best_post(&state.db, viewer.account_id)
            .await
            .map_err(db_error)?;
        let target_post = best_post(&state.db, id).await.map_err(db_error)?;
        if blacklist_protected(actor_post, target_post) {
            return Err(bad(
                "You can't blacklist a leader you don't outrank, including another leader at your level",
            ));
        }
    }
    let old_restriction: Option<i16> = sqlx::query_scalar(
        "SELECT MAX(restriction) FROM blacklist_entries WHERE source = 'nexus' AND account_id = $1",
    )
    .bind(id)
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    if old_restriction.is_some_and(|level| level > viewer_restriction(&viewer)) {
        return Err(bad(
            "This account's blacklist reason is above your restriction level",
        ));
    }
    let by = actor_name(&state, viewer.account_id).await;
    // Decrypt before the wipe. CCP is told only after the ban commits, from memory.
    let held = crate::emergency::decrypt_for_ban(&state, id)
        .await
        .map_err(db_error)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let added = blacklist::blacklist_account(
        &mut tx,
        id,
        &by,
        viewer.account_id,
        reason,
        input.restriction,
    )
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "blacklist.account_added",
        "account",
        id,
        json!({
            "characters": added,
            "from_restriction": old_restriction,
            "restriction": input.restriction,
            "esi_grants": held.len(),
        }),
    )
    .await?;
    crate::emergency::revoke_oidc_tx(&mut tx, Some(id))
        .await
        .map_err(db_error)?;
    // Again, as the last writes: a sign-in that committed during this transaction is
    // still visible here and must not keep a token or a session.
    crate::emergency::wipe_scope(&mut tx, Some(id))
        .await
        .map_err(db_error)?;
    sqlx::query("DELETE FROM sessions WHERE account_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    // Same commit as the wipe. A crash after this cannot leave ciphertext gone and no
    // job row for startup to mark interrupted.
    let job_id = if held.is_empty() {
        None
    } else {
        Some(
            crate::emergency::insert_ban_job(&mut tx, viewer.account_id, id, held.len() as i32)
                .await
                .map_err(db_error)?,
        )
    };
    tx.commit().await.map_err(db_error)?;
    if let Some(job_id) = job_id {
        crate::emergency::spawn_ban_ccp(&state, viewer.account_id, job_id, held);
    }
    let character_ids: Vec<i64> =
        sqlx::query_scalar("SELECT character_id FROM characters WHERE account_id = $1")
            .bind(id)
            .fetch_all(&state.db)
            .await
            .map_err(db_error)?;
    for character_id in character_ids {
        state.token_cache.forget(character_id);
    }
    let _ = super::purge::purge_derived(&state.db).await;
    // Back to the default State; Discord roles follow.
    state_engine::evaluate_account_state(&state.db, id, ip)
        .await
        .map_err(db_error)?;
    refresh_summary(&state, id).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn lift_account(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    same_origin(&state, &headers)?;
    require(&viewer, BLACKLIST_PERMISSION)?;
    crate::mfa::require_step_up(&state, &viewer, crate::mfa::Level::Any, "blacklist.remove")
        .await?;
    let old: Option<(Option<DateTime<Utc>>, Option<i16>)> = sqlx::query_as(
        "SELECT a.blacklisted_at,
                (SELECT MAX(restriction) FROM blacklist_entries e
                 WHERE e.source = 'nexus' AND e.account_id = a.id)
         FROM accounts a WHERE a.id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let Some((was_at, max_restriction)) = old else {
        return Err(not_found("Account"));
    };
    if max_restriction.is_some_and(|level| level > viewer_restriction(&viewer)) {
        return Err(bad(
            "This account's blacklist reason is above your restriction level",
        ));
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let removed = blacklist::lift_account(&mut tx, id)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "blacklist.account_lifted",
        "account",
        id,
        json!({
            "entries_removed": removed,
            "was_blacklisted": was_at.is_some(),
            "from_restriction": max_restriction,
        }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    state_engine::evaluate_account_state(&state.db, id, ip)
        .await
        .map_err(db_error)?;
    refresh_summary(&state, id).await;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// The blacklist itself
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct BlacklistQuery {
    q: Option<String>,
    source: Option<String>,
}

fn may_read_blacklist(viewer: &CurrentAccount) -> Result<(), AdminError> {
    if viewer.has_permission(BLACKLIST_PERMISSION)
        || viewer.has_permission(MANAGE_PERMISSION)
        || viewer.has_permission(HR_VIEW)
    {
        Ok(())
    } else {
        Err((StatusCode::FORBIDDEN, "Missing required permission".into()))
    }
}

async fn list_blacklist(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Query(q): Query<BlacklistQuery>,
) -> Result<Json<Value>, AdminError> {
    may_read_blacklist(&viewer)?;
    let search =
        q.q.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| format!("%{}%", crate::audit::like_escape(s)));
    let rows: Vec<Entry> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {ENTRY_COLS} FROM blacklist_entries
         WHERE ($1::text IS NULL OR name ILIKE $1 OR main_name ILIKE $1)
           AND ($2::text IS NULL OR source = $2)
         ORDER BY source DESC, lower(name) LIMIT 500"
    )))
    .bind(search)
    .bind(q.source.filter(|s| s == "alliance" || s == "nexus"))
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let level = viewer_restriction(&viewer);
    let counts: Vec<(String, i64)> =
        sqlx::query_as("SELECT source, COUNT(*) FROM blacklist_entries GROUP BY source")
            .fetch_all(&state.db)
            .await
            .map_err(db_error)?;
    Ok(Json(json!({
        "entries": rows.into_iter().map(|e| redact(e, level)).collect::<Vec<_>>(),
        "counts": counts.into_iter().collect::<std::collections::HashMap<_, _>>(),
        "can_manage": viewer.has_permission(BLACKLIST_PERMISSION),
        "restriction_level": level,
    })))
}

#[derive(Deserialize)]
struct EntityInput {
    name: String,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    restriction: i16,
}

async fn add_blacklist_entry(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<EntityInput>,
) -> Result<Json<Value>, AdminError> {
    same_origin(&state, &headers)?;
    require(&viewer, BLACKLIST_PERMISSION)?;
    crate::mfa::require_step_up(&state, &viewer, crate::mfa::Level::Any, "blacklist.add").await?;
    let reason = input.reason.trim();
    if reason.is_empty() || reason.chars().count() > 2000 {
        return Err(bad("Give a reason (up to 2000 characters)"));
    }
    if !(0..=viewer_restriction(&viewer)).contains(&input.restriction) {
        return Err(bad("Pick a restriction you're allowed to read"));
    }
    let (id, kind, name) = blacklist::lookup_name(&state, &input.name)
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, e))?
        .ok_or_else(|| bad("EVE has no character, corporation or alliance by that exact name"))?;
    // A character already on Nexus: blacklist its whole account instead.
    let on_nexus: Option<Uuid> =
        sqlx::query_scalar("SELECT account_id FROM characters WHERE character_id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(db_error)?;
    if on_nexus.is_some() {
        return Err(bad(
            "That character is on Nexus: blacklist its account from the account page",
        ));
    }
    let home: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM org_units WHERE eve_id = $1)")
            .bind(id)
            .fetch_one(&state.db)
            .await
            .map_err(db_error)?;
    if home {
        return Err(bad("That's one of our own corporations or alliances"));
    }
    let existing: Option<(i16, bool)> = sqlx::query_as(
        "SELECT restriction, reason <> '' FROM blacklist_entries
         WHERE source = 'nexus' AND entity_id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    if existing
        .as_ref()
        .is_some_and(|(level, _)| *level > viewer_restriction(&viewer))
    {
        return Err(bad("That entry is above your restriction level"));
    }
    let by = actor_name(&state, viewer.account_id).await;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query(
        "INSERT INTO blacklist_entries (source, entity_id, entity_type, name, reason, added_by,
                                        added_on, restriction, added_by_account)
         VALUES ('nexus', $1, $2, $3, $4, $5, to_char(NOW(), 'Mon FMDD, YYYY'), $6, $7)
         ON CONFLICT (entity_id) WHERE source = 'nexus' DO UPDATE SET reason = EXCLUDED.reason,
             restriction = EXCLUDED.restriction, name = EXCLUDED.name",
    )
    .bind(id)
    .bind(kind)
    .bind(&name)
    .bind(reason)
    .bind(&by)
    .bind(input.restriction)
    .bind(viewer.account_id)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "blacklist.entry_added",
        kind,
        id,
        json!({
            "name": name,
            "from_restriction": existing.as_ref().map(|(level, _)| level),
            "restriction": input.restriction,
            "replaced": existing.is_some(),
        }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(json!({ "id": id, "kind": kind, "name": name })))
}

async fn remove_blacklist_entry(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<StatusCode, AdminError> {
    same_origin(&state, &headers)?;
    require(&viewer, BLACKLIST_PERMISSION)?;
    crate::mfa::require_step_up(&state, &viewer, crate::mfa::Level::Any, "blacklist.remove")
        .await?;
    let row: Option<(String, Option<Uuid>, String, Option<i64>, i16)> = sqlx::query_as(
        "SELECT source, account_id, name, entity_id, restriction FROM blacklist_entries WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let Some((source, account, name, entity, restriction)) = row else {
        return Err(not_found("Entry"));
    };
    if restriction > viewer_restriction(&viewer) {
        return Err(bad("That entry is above your restriction level"));
    }
    if source != "nexus" {
        return Err(bad(
            "Alliance entries come from the sheet: change them there",
        ));
    }
    if account.is_some() {
        return Err(bad(
            "This entry belongs to a blacklisted account: lift it from the account page",
        ));
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query("DELETE FROM blacklist_entries WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "blacklist.entry_removed",
        "blacklist_entry",
        entity.unwrap_or(id),
        json!({ "name": name, "from_restriction": restriction }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct Threshold {
    key: &'static str,
    value: f64,
    default: f64,
    description: &'static str,
}

async fn settings(
    State(state): State<AppState>,
    viewer: CurrentAccount,
) -> Result<Json<Value>, AdminError> {
    require(&viewer, MANAGE_PERMISSION)?;
    let config = load_config(&state.db).await.map_err(db_error)?;
    let thresholds: Vec<Threshold> = DEFAULT_THRESHOLDS
        .iter()
        .map(|(k, v, d)| Threshold {
            key: k,
            value: config.threshold(k),
            default: *v,
            description: d,
        })
        .collect();
    let patterns = report::patterns(&state.db, false).await.map_err(db_error)?;
    let hook = webhook(&state).await;
    let (webhook_set, webhook_valid, webhook_error) = match &hook {
        Ok(Some(url)) => (true, alerts::valid_webhook(url), None),
        Ok(None) => (false, false, None),
        Err(e) => (true, false, Some(e.as_str())),
    };
    let (findings, accounts): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COUNT(DISTINCT account_id) FROM reporter_findings WHERE status = 'new'",
    )
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    // The HR queue hides superadmins and anyone already in a member State. The count above
    // does not, so the page can say why a number here is missing from the queue.
    let (queue_findings, queue_accounts): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COUNT(DISTINCT f.account_id)
         FROM reporter_findings f
         JOIN accounts a ON a.id = f.account_id
         LEFT JOIN states st ON st.id = a.state_id
         WHERE f.status = 'new'
           AND NOT a.is_superadmin
           AND (a.state_id IS NULL OR COALESCE(st.is_default, TRUE))",
    )
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    let org_configured: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM org_units)")
        .fetch_one(&state.db)
        .await
        .map_err(db_error)?;
    Ok(Json(json!({
        "thresholds": thresholds,
        "retention_days": config.retention(),
        "retention_max": super::RETENTION_MAX,
        "alert_mediums": config.alert_mediums,
        "alert_new_users": config.alert_new_users,
        "digest": config.digest,
        // The sheet link is a superadmin setting. Other holders of reporter.manage see the status only.
        "alliance_blacklist_url": if viewer.is_superadmin { config.alliance_blacklist_url.as_str() } else { "" },
        "can_set_secrets": viewer.is_superadmin,
        "alliance_blacklist_status": config.alliance_blacklist_status,
        "alliance_blacklist_fetched_at": config.alliance_blacklist_fetched_at,
        // Never the URL itself: it is a secret.
        "webhook_set": webhook_set,
        "webhook_valid": webhook_valid,
        "webhook_error": webhook_error,
        "digest_sent_at": config.digest_sent_at,
        "last_run_at": config.last_run_at,
        "last_run": config.last_run,
        "patterns": patterns,
        "open_findings": findings,
        "accounts_with_findings": accounts,
        "queue_findings": queue_findings,
        "queue_accounts": queue_accounts,
        "org_configured": org_configured,
    })))
}

#[derive(Deserialize)]
struct SettingsInput {
    thresholds: Option<std::collections::BTreeMap<String, f64>>,
    retention_days: Option<i64>,
    alert_mediums: Option<bool>,
    alert_new_users: Option<bool>,
    digest: Option<String>,
    alliance_blacklist_url: Option<String>,
}

async fn save_settings(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<SettingsInput>,
) -> Result<StatusCode, AdminError> {
    same_origin(&state, &headers)?;
    require(&viewer, MANAGE_PERMISSION)?;
    let mut config: Config = load_config(&state.db).await.map_err(db_error)?;
    let before = config.clone();
    let mut changed: Vec<String> = Vec::new();
    let mut from = serde_json::Map::new();
    let mut to = serde_json::Map::new();
    if let Some(t) = input.thresholds {
        for (k, v) in t {
            if !DEFAULT_THRESHOLDS.iter().any(|(d, _, _)| *d == k) {
                return Err(bad(format!("Unknown setting {k}")));
            }
            if !v.is_finite() || v.abs() > 1e15 {
                return Err(bad(format!("{k} must be a number")));
            }
            if (k.ends_with("_standing_max") || k.ends_with("_standing_min"))
                && !(-10.0..=10.0).contains(&v)
            {
                return Err(bad("Standings run from -10 to 10"));
            }
            if !k.contains("standing") && v < 0.0 {
                return Err(bad(format!("{k} can't be negative")));
            }
            from.insert(k.clone(), json!(before.threshold(&k)));
            to.insert(k.clone(), json!(v));
            changed.push(k.clone());
            config.thresholds.insert(k, v);
        }
    }
    if let Some(d) = input.retention_days {
        if !(super::RETENTION_MIN..=super::RETENTION_MAX).contains(&d) {
            return Err(bad(format!(
                "Keep findings for {} to {} days",
                super::RETENTION_MIN,
                super::RETENTION_MAX
            )));
        }
        from.insert("retention_days".into(), json!(before.retention_days));
        to.insert("retention_days".into(), json!(d));
        config.retention_days = d;
        changed.push("retention_days".into());
    }
    if let Some(v) = input.alert_mediums {
        from.insert("alert_mediums".into(), json!(before.alert_mediums));
        to.insert("alert_mediums".into(), json!(v));
        config.alert_mediums = v;
        changed.push("alert_mediums".into());
    }
    if let Some(v) = input.alert_new_users {
        from.insert("alert_new_users".into(), json!(before.alert_new_users));
        to.insert("alert_new_users".into(), json!(v));
        config.alert_new_users = v;
        changed.push("alert_new_users".into());
    }
    if let Some(d) = input.digest {
        if !["off", "daily", "weekly"].contains(&d.as_str()) {
            return Err(bad("Digest must be off, daily or weekly"));
        }
        from.insert("digest".into(), json!(before.digest));
        to.insert("digest".into(), json!(d));
        config.digest = d;
        changed.push("digest".into());
    }
    if let Some(url) = input.alliance_blacklist_url {
        if !viewer.is_superadmin {
            return Err((
                StatusCode::FORBIDDEN,
                "Only a superadmin can set the alliance blacklist sheet".into(),
            ));
        }
        let url = url.trim().to_string();
        if !url.is_empty() {
            blacklist::export_url(&url).map_err(bad)?;
        }
        if url != config.alliance_blacklist_url {
            crate::mfa::require_step_up(
                &state,
                &viewer,
                crate::mfa::Level::Any,
                "reporter.sheet_url",
            )
            .await?;
        }
        if url != config.alliance_blacklist_url {
            config.alliance_blacklist_fetched_at = None;
            config.alliance_blacklist_tried_at = None;
        }
        from.insert(
            "alliance_blacklist_url".into(),
            json!(before.alliance_blacklist_url),
        );
        to.insert("alliance_blacklist_url".into(), json!(&url));
        config.alliance_blacklist_url = url;
        changed.push("alliance_blacklist_url".into());
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    save_config(&mut *tx, &config).await.map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "reporter.settings_changed",
        "system_config",
        "reporter.config",
        json!({ "changed": changed, "from": from, "to": to }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct WebhookInput {
    url: Option<String>,
}

async fn save_webhook(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<WebhookInput>,
) -> Result<StatusCode, AdminError> {
    same_origin(&state, &headers)?;
    require(&viewer, MANAGE_PERMISSION)?;
    if !viewer.is_superadmin {
        return Err((
            StatusCode::FORBIDDEN,
            "Only a superadmin can set the Discord webhook".into(),
        ));
    }
    crate::mfa::require_step_up(&state, &viewer, crate::mfa::Level::Any, "reporter.webhook")
        .await?;
    let url = input
        .url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty());
    if let Some(u) = url
        && !alerts::valid_webhook(u)
    {
        return Err(bad(
            "That isn't a Discord webhook link (https://discord.com/api/webhooks/...)",
        ));
    }
    let previous = match webhook(&state).await {
        Ok(url) => url.as_deref().and_then(super::webhook_id_suffix),
        Err(_) => Some("unreadable".into()),
    };
    let mut tx = state.db.begin().await.map_err(db_error)?;
    set_webhook(&state, &mut tx, url)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        if url.is_some() {
            "reporter.webhook_set"
        } else {
            "reporter.webhook_removed"
        },
        "system_config",
        "reporter.discord_webhook",
        json!({
            "from_id_suffix": previous,
            "to_id_suffix": url.and_then(super::webhook_id_suffix),
        }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn action(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(action): Path<String>,
) -> Result<Json<Value>, AdminError> {
    same_origin(&state, &headers)?;
    require(&viewer, MANAGE_PERMISSION)?;
    let message = match action.as_str() {
        "run" => {
            sqlx::query(
                "INSERT INTO background_jobs (queue, priority, payload, max_attempts)
                 SELECT $1, 'standard'::job_priority, '{\"force\": true}'::jsonb, 1
                 WHERE NOT EXISTS (SELECT 1 FROM background_jobs
                                   WHERE queue = $1 AND failed_at IS NULL AND locked_at IS NULL)",
            )
            .bind(RUN_QUEUE)
            .execute(&state.db)
            .await
            .map_err(db_error)?;
            "A check run is queued; it starts within a few seconds.".to_string()
        }
        "test" => alerts::send_test(&state)
            .await
            .map_err(|e| (StatusCode::BAD_GATEWAY, e))?,
        "digest" => alerts::send_digest(&state, true)
            .await
            .map_err(|e| (StatusCode::BAD_GATEWAY, e))?,
        "sheet" => blacklist::sync_alliance_sheet(&state)
            .await
            .map_err(|e| (StatusCode::BAD_GATEWAY, e))?,
        _ => return Err(not_found("Action")),
    };
    let mut tx = state.db.begin().await.map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        &format!("reporter.action_{action}"),
        "system_config",
        "reporter.config",
        json!({}),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(json!({ "message": message })))
}

// ---------------------------------------------------------------------------
// Hostile and friendly lists
// ---------------------------------------------------------------------------

async fn lists(
    State(state): State<AppState>,
    viewer: CurrentAccount,
) -> Result<Json<Value>, AdminError> {
    require(&viewer, MANAGE_PERMISSION)?;
    let config = load_config(&state.db).await.map_err(db_error)?;
    let manual: Vec<(i64, String, i64, String, String, String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT e.id, e.list_name, e.entity_id, e.entity_type, e.name, e.note, e.added_at
         FROM reporter_list_entries e ORDER BY e.list_name, lower(e.name)",
    )
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let built = super::lists::build(&state.db, &config)
        .await
        .map_err(db_error)?;
    // Standings from home corporations and alliances, for the page to show where they come from.
    let (hostile, friendly): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*) FILTER (WHERE standing <= $1), COUNT(*) FILTER (WHERE standing >= $2)
         FROM contact_standings cs
         WHERE cs.owner_id IN (SELECT eve_id FROM org_units WHERE eve_id IS NOT NULL)",
    )
    .bind(config.threshold("hostile_standing_max") as f32)
    .bind(config.threshold("friendly_standing_min") as f32)
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    // A friendly manual entry hides a blacklist hit. The page says so, or the override is invisible.
    let overrides: Vec<(String, i64, String)> = sqlx::query_as(
        "SELECT e.name, e.entity_id, b.source
         FROM reporter_list_entries e
         JOIN blacklist_entries b ON b.entity_id = e.entity_id
         WHERE e.list_name = 'friendly'
         ORDER BY lower(e.name)",
    )
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(json!({
        "manual": manual.into_iter().map(|(id, list, eid, kind, name, note, at)| json!({
            "id": id, "list": list, "entity_id": eid, "entity_type": kind, "name": name,
            "note": note, "added_at": at,
        })).collect::<Vec<_>>(),
        "total": built.len(),
        "hostile_total": built.hostile_count(),
        "from_standings": { "hostile": hostile, "friendly": friendly },
        "hostile_standing_max": config.threshold("hostile_standing_max"),
        "friendly_standing_min": config.threshold("friendly_standing_min"),
        "friendly_overrides": overrides.into_iter().map(|(name, entity_id, source)| json!({
            "name": name, "entity_id": entity_id, "blacklist_source": source,
        })).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
struct ListInput {
    list: String,
    name: String,
    #[serde(default)]
    note: String,
}

async fn add_list_entry(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<ListInput>,
) -> Result<Json<Value>, AdminError> {
    same_origin(&state, &headers)?;
    require(&viewer, MANAGE_PERMISSION)?;
    if input.list != "hostile" && input.list != "friendly" {
        return Err(bad("List must be hostile or friendly"));
    }
    if input.note.chars().count() > 300 {
        return Err(bad("Keep the note under 300 characters"));
    }
    let (id, kind, name) = blacklist::lookup_name(&state, &input.name)
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, e))?
        .ok_or_else(|| bad("EVE has no character, corporation or alliance by that exact name"))?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query(
        "INSERT INTO reporter_list_entries (list_name, entity_id, entity_type, name, note, added_by)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (list_name, entity_id) DO UPDATE SET note = EXCLUDED.note, name = EXCLUDED.name",
    )
    .bind(&input.list)
    .bind(id)
    .bind(kind)
    .bind(&name)
    .bind(input.note.trim())
    .bind(viewer.account_id)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    // One entity is on one list.
    sqlx::query("DELETE FROM reporter_list_entries WHERE entity_id = $1 AND list_name <> $2")
        .bind(id)
        .bind(&input.list)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "reporter.list_entry_added",
        kind,
        id,
        json!({ "list": input.list, "name": name }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(json!({ "id": id, "kind": kind, "name": name })))
}

async fn remove_list_entry(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<StatusCode, AdminError> {
    same_origin(&state, &headers)?;
    require(&viewer, MANAGE_PERMISSION)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let gone: Option<(String, i64, String)> = sqlx::query_as(
        "DELETE FROM reporter_list_entries WHERE id = $1 RETURNING list_name, entity_id, name",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let Some((list, entity, name)) = gone else {
        return Err(not_found("Entry"));
    };
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "reporter.list_entry_removed",
        "entity",
        entity,
        json!({ "list": list, "name": name }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct PatternInput {
    enabled: Option<bool>,
    base_score: Option<i16>,
}

async fn save_pattern(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(key): Path<String>,
    Json(input): Json<PatternInput>,
) -> Result<StatusCode, AdminError> {
    same_origin(&state, &headers)?;
    require(&viewer, MANAGE_PERMISSION)?;
    if input.base_score.is_some_and(|s| !(0..=100).contains(&s)) {
        return Err(bad("Score must be 0 to 100"));
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let found = sqlx::query(
        "UPDATE reporter_patterns SET enabled = COALESCE($2, enabled),
                base_score = COALESCE($3, base_score)
         WHERE key = $1",
    )
    .bind(&key)
    .bind(input.enabled)
    .bind(input.base_score)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?
    .rows_affected();
    if found == 0 {
        return Err(not_found("Report rule"));
    }
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "reporter.pattern_changed",
        "reporter_pattern",
        &key,
        json!({ "enabled": input.enabled, "base_score": input.base_score }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// HR: the applicant queue
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct Applicant {
    account_id: Uuid,
    main_name: Option<String>,
    main_id: Option<i64>,
    corporation_id: Option<i64>,
    corporation: Option<String>,
    characters: i64,
    registered: DateTime<Utc>,
    blacklisted: bool,
    high: Option<i32>,
    medium: Option<i32>,
    background: Option<i32>,
    top: Option<String>,
    summary_built: Option<DateTime<Utc>>,
    status: String,
    claimed_by: Option<String>,
    note: String,
    reviewed_at: Option<DateTime<Utc>>,
    /// True when this viewer holds the claim. Only they can approve, reject or release.
    claimed_by_me: bool,
}

#[derive(Deserialize)]
struct ApplicantQuery {
    /// open (new and claimed, the default) | approved | rejected | all
    status: Option<String>,
}

async fn applicants(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Query(q): Query<ApplicantQuery>,
) -> Result<Json<Value>, AdminError> {
    if !(viewer.has_permission(HR_VIEW) || viewer.has_permission(HR_ACT)) {
        return Err((StatusCode::FORBIDDEN, "Missing required permission".into()));
    }
    let status = q.status.unwrap_or_else(|| "open".into());
    let mut rows: Vec<Applicant> = sqlx::query_as(
        "SELECT a.id AS account_id, m.character_name AS main_name, m.character_id AS main_id,
                m.corporation_id, cn.name AS corporation,
                (SELECT COUNT(*) FROM characters c WHERE c.account_id = a.id) AS characters,
                a.created_at AS registered, a.blacklisted_at IS NOT NULL AS blacklisted,
                s.high, s.medium, s.background, s.top, s.built_at AS summary_built,
                COALESCE(r.status, 'new') AS status,
                (SELECT character_name FROM characters c WHERE c.account_id = r.claimed_by
                 ORDER BY c.is_main DESC LIMIT 1) AS claimed_by,
                COALESCE(r.note, '') AS note, r.updated_at AS reviewed_at,
                r.claimed_by = $2 AS claimed_by_me
         FROM accounts a
         LEFT JOIN states st ON st.id = a.state_id
         LEFT JOIN characters m ON m.account_id = a.id AND m.is_main
         LEFT JOIN eve_entity_names cn ON cn.id = m.corporation_id
         LEFT JOIN reporter_summaries s ON s.account_id = a.id
         LEFT JOIN hr_reviews r ON r.account_id = a.id
         WHERE (a.state_id IS NULL OR COALESCE(st.is_default, TRUE))
           AND NOT a.is_superadmin
           AND CASE $1 WHEN 'open' THEN COALESCE(r.status, 'new') IN ('new', 'claimed')
                       WHEN 'all' THEN TRUE
                       ELSE COALESCE(r.status, 'new') = $1 END
         ORDER BY COALESCE(s.high, 0) DESC, COALESCE(s.medium, 0) DESC, a.created_at DESC
         LIMIT 500",
    )
    .bind(&status)
    .bind(viewer.account_id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    // Report columns are hr.audit.view. Acting on the queue does not include reading them.
    if !viewer.has_permission(HR_VIEW) {
        for row in &mut rows {
            row.high = None;
            row.medium = None;
            row.background = None;
            row.top = None;
            row.summary_built = None;
        }
    }
    log_view(
        &state,
        &viewer,
        ip,
        viewer.account_id,
        "hr.applicants_viewed",
        &status,
    )
    .await?;
    Ok(Json(json!({
        "applicants": rows,
        "can_act": viewer.has_permission(HR_ACT),
        "can_view_reports": viewer.has_permission(HR_VIEW),
    })))
}

#[derive(Deserialize)]
struct ReviewInput {
    /// claim | release | approve | reject | reopen
    action: String,
    #[serde(default)]
    note: Option<String>,
}

async fn review_applicant(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<ReviewInput>,
) -> Result<StatusCode, AdminError> {
    same_origin(&state, &headers)?;
    require(&viewer, HR_ACT)?;
    let note = input
        .note
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty());
    if note.is_some_and(|n| n.chars().count() > 2000) {
        return Err(bad("Keep the note under 2000 characters"));
    }
    apply_hr_review(&state.db, &viewer, ip, id, &input.action, note).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn apply_hr_review(
    db: &sqlx::PgPool,
    viewer: &CurrentAccount,
    ip: Option<std::net::IpAddr>,
    id: Uuid,
    action: &str,
    note: Option<&str>,
) -> Result<(), AdminError> {
    let applicant: Option<bool> = sqlx::query_scalar(
        "SELECT NOT a.is_superadmin
            AND (a.state_id IS NULL OR COALESCE(s.is_default, TRUE))
         FROM accounts a LEFT JOIN states s ON s.id = a.state_id
         WHERE a.id = $1",
    )
    .bind(id)
    .fetch_optional(db)
    .await
    .map_err(db_error)?;
    if applicant != Some(true) {
        return Err(not_found("Applicant"));
    }
    let mut tx = db.begin().await.map_err(db_error)?;
    let current: Option<(String, Option<Uuid>)> = sqlx::query_as(
        "SELECT status, claimed_by FROM hr_reviews WHERE account_id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let (from_status, claimed_by) = current.clone().unwrap_or_else(|| ("new".into(), None));
    let to_status = match action {
        "claim" => {
            if from_status != "new" {
                return Err(conflict("Someone else already claimed or decided this"));
            }
            "claimed"
        }
        "release" => {
            if from_status != "claimed" || claimed_by != Some(viewer.account_id) {
                return Err(conflict("Only the person who claimed this can release it"));
            }
            "new"
        }
        "approve" | "reject" => {
            if from_status != "claimed" || claimed_by != Some(viewer.account_id) {
                return Err(conflict("Only the person who claimed this can decide it"));
            }
            if action == "approve" {
                "approved"
            } else {
                "rejected"
            }
        }
        "reopen" => {
            if from_status != "approved" && from_status != "rejected" {
                return Err(conflict("Only a decision can be reopened"));
            }
            "new"
        }
        _ => {
            return Err(bad(
                "Action must be claim, release, approve, reject or reopen",
            ));
        }
    };
    let wrote = if current.is_none() {
        sqlx::query(
            "INSERT INTO hr_reviews (account_id, status, claimed_by, note)
             VALUES ($1, $2, $3, COALESCE($4, ''))
             ON CONFLICT (account_id) DO NOTHING",
        )
        .bind(id)
        .bind(to_status)
        .bind(viewer.account_id)
        .bind(note)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?
        .rows_affected()
    } else {
        sqlx::query(
            "UPDATE hr_reviews
             SET status = $2,
                 claimed_by = CASE WHEN $2 = 'new' THEN NULL ELSE $3 END,
                 note = COALESCE($4, note),
                 updated_at = NOW()
             WHERE account_id = $1 AND status = $5
               AND claimed_by IS NOT DISTINCT FROM $6",
        )
        .bind(id)
        .bind(to_status)
        .bind(viewer.account_id)
        .bind(note)
        .bind(&from_status)
        .bind(claimed_by)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?
        .rows_affected()
    };
    if wrote == 0 {
        return Err(conflict("Someone else updated this application first"));
    }
    sqlx::query(
        "INSERT INTO hr_review_events (account_id, actor_id, action, from_status, to_status, note)
         VALUES ($1, $2, $3, $4, $5, COALESCE($6, ''))",
    )
    .bind(id)
    .bind(viewer.account_id)
    .bind(action)
    .bind(&from_status)
    .bind(to_status)
    .bind(note)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        &format!("hr.applicant_{action}"),
        "account",
        id,
        json!({ "from_status": from_status, "status": to_status, "note": note }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(())
}
