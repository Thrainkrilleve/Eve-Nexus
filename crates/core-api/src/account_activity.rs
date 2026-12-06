// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! The rest of the account overview: Market, Contracts, Mail, Notifications, Contacts, Kills
//! and History tabs (roadmap: character overview step 3). Same rules as account.rs:
//!
//! - **Who:** the owner, a leader of a unit at or above the owner's main, or a superadmin
//!   (`account::access`); anyone else gets 404. A leader's view of each tab is audit-logged.
//! - **Categories:** a tab only lists characters whose token grants its category now.
//! - **Mail:** only headers are stored. The text of a mail is fetched from EVE when someone
//!   opens it and is never stored. Every mail a leader or superadmin opens is written to the
//!   audit log (`account.mail_read`), not just once per 10 minutes like tab views.

use crate::{
    AppState,
    account::{
        PAGE_SIZE, TypeView, access, audit_view, leader_scope, names_for, page_of, pick, types_for,
        visible,
    },
    admin::{AdminError, audit, db_error, not_found},
    client_ip::ClientIp,
    pilot,
    session::CurrentAccount,
    tokens,
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::get,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/accounts/{id}/market", get(market))
        .route("/accounts/{id}/contracts", get(contracts))
        .route("/accounts/{id}/mail", get(mail))
        .route("/accounts/{id}/mail/{character}/{mail_id}", get(mail_body))
        .route("/accounts/{id}/notifications", get(notifications))
        .route("/accounts/{id}/contacts", get(contacts))
        .route("/accounts/{id}/kills", get(kills))
        .route("/accounts/{id}/history", get(history))
}

#[derive(Deserialize)]
struct TabQuery {
    character: Option<i64>,
    page: Option<i64>,
    /// Tab-specific filter: market `open|history`, contracts `outstanding|finished`,
    /// contacts `contacts|standings`, kills `kills|losses`, notifications a type.
    filter: Option<String>,
    q: Option<String>,
}

impl TabQuery {
    fn search(&self) -> Option<String> {
        self.q
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| format!("%{}%", crate::audit::like_escape(s)))
    }
    fn filter(&self) -> Option<&str> {
        self.filter.as_deref().filter(|s| !s.is_empty())
    }
}

/// What every tab returns around its rows.
#[derive(Serialize)]
struct Tab<T: Serialize> {
    /// Characters of the account whose token grants the tab's category.
    characters: Vec<i64>,
    rows: Vec<T>,
    total: i64,
    page: i64,
    names: HashMap<i64, String>,
    types: HashMap<i32, TypeView>,
    /// Tab-specific totals and filter choices.
    extra: Value,
}

/// Access check, audit and the characters to show, for one tab.
async fn open_tab(
    state: &AppState,
    viewer: &CurrentAccount,
    ip: Option<std::net::IpAddr>,
    owner: Uuid,
    tab: &str,
    category: &str,
    character: Option<i64>,
) -> Result<(Vec<i64>, Vec<i64>), AdminError> {
    let leader_of = access(&state.db, viewer, owner).await?;
    audit_view(state, viewer, ip, owner, tab, &leader_of).await?;
    let all = visible(&state.db, owner, category, leader_scope(viewer, owner)).await?;
    let ids = pick(&all, character);
    Ok((all, ids))
}

// ---------------------------------------------------------------------------
// Market orders
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct OrderRow {
    character_id: i64,
    order_id: i64,
    type_id: i32,
    location_id: i64,
    is_buy_order: bool,
    price: f64,
    volume_total: i32,
    volume_remain: i32,
    issued: DateTime<Utc>,
    duration: i32,
    state: String,
    escrow: Option<f64>,
    is_corporation: bool,
    #[serde(skip)]
    total: i64,
}

async fn market(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
    Query(q): Query<TabQuery>,
) -> Result<Json<Tab<OrderRow>>, AdminError> {
    let db = &state.db;
    let (characters, ids) =
        open_tab(&state, &viewer, ip, id, "market", "market", q.character).await?;
    let page = page_of(q.page);
    let open = q.filter() != Some("history");
    let rows: Vec<OrderRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT character_id, order_id, type_id, location_id, is_buy_order, price, volume_total,
                volume_remain, issued, duration, state, escrow, is_corporation,
                COUNT(*) OVER () AS total
         FROM character_market_orders
         WHERE character_id = ANY($1) AND (state = 'open') = $2
         ORDER BY issued DESC, order_id DESC
         LIMIT {PAGE_SIZE} OFFSET $3"
    )))
    .bind(&ids)
    .bind(open)
    .bind(page * PAGE_SIZE)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let (sell, escrow, open_count): (f64, f64, i64) = sqlx::query_as(
        "SELECT COALESCE(SUM(price * volume_remain) FILTER (WHERE NOT is_buy_order), 0)::float8,
                COALESCE(SUM(escrow) FILTER (WHERE is_buy_order), 0)::float8,
                COUNT(*)
         FROM character_market_orders WHERE character_id = ANY($1) AND state = 'open'",
    )
    .bind(&ids)
    .fetch_one(db)
    .await
    .map_err(db_error)?;
    let total = rows.first().map(|r| r.total).unwrap_or(0);
    let names = names_for(&state, rows.iter().map(|r| r.location_id)).await?;
    let types = types_for(&state, rows.iter().map(|r| r.type_id)).await?;
    Ok(Json(Tab {
        characters,
        rows,
        total,
        page,
        names,
        types,
        extra: json!({ "sell_value": sell, "buy_escrow": escrow, "open": open_count }),
    }))
}

// ---------------------------------------------------------------------------
// Contracts
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct ContractRow {
    character_id: i64,
    contract_id: i64,
    kind: String,
    status: String,
    availability: String,
    issuer_id: i64,
    issuer_corporation_id: i64,
    assignee_id: Option<i64>,
    acceptor_id: Option<i64>,
    for_corporation: bool,
    date_issued: DateTime<Utc>,
    date_expired: Option<DateTime<Utc>>,
    date_completed: Option<DateTime<Utc>>,
    price: Option<f64>,
    reward: Option<f64>,
    collateral: Option<f64>,
    buyout: Option<f64>,
    volume: Option<f64>,
    title: Option<String>,
    start_location_id: Option<i64>,
    end_location_id: Option<i64>,
    #[serde(skip)]
    total: i64,
}

async fn contracts(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
    Query(q): Query<TabQuery>,
) -> Result<Json<Tab<ContractRow>>, AdminError> {
    let db = &state.db;
    let (characters, ids) = open_tab(
        &state,
        &viewer,
        ip,
        id,
        "contracts",
        "contracts",
        q.character,
    )
    .await?;
    let page = page_of(q.page);
    // NULL: everything; TRUE: still open; FALSE: finished.
    let outstanding = match q.filter() {
        Some("outstanding") => Some(true),
        Some("finished") => Some(false),
        _ => None,
    };
    let rows: Vec<ContractRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT character_id, contract_id, kind, status, availability, issuer_id,
                issuer_corporation_id, assignee_id, acceptor_id, for_corporation, date_issued,
                date_expired, date_completed, price, reward, collateral, buyout, volume, title,
                start_location_id, end_location_id, COUNT(*) OVER () AS total
         FROM character_contracts
         WHERE character_id = ANY($1)
           AND ($2::bool IS NULL OR (status IN ('outstanding', 'in_progress')) = $2)
           AND ($4::text IS NULL OR title ILIKE $4)
         ORDER BY date_issued DESC, contract_id DESC
         LIMIT {PAGE_SIZE} OFFSET $3"
    )))
    .bind(&ids)
    .bind(outstanding)
    .bind(page * PAGE_SIZE)
    .bind(q.search())
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let total = rows.first().map(|r| r.total).unwrap_or(0);
    let mut ids_to_name: BTreeSet<i64> = BTreeSet::new();
    for r in &rows {
        ids_to_name.extend([r.issuer_id, r.issuer_corporation_id]);
        ids_to_name.extend(r.assignee_id);
        ids_to_name.extend(r.acceptor_id);
        ids_to_name.extend(r.start_location_id);
        ids_to_name.extend(r.end_location_id);
    }
    let names = names_for(&state, ids_to_name).await?;
    Ok(Json(Tab {
        characters,
        rows,
        total,
        page,
        names,
        types: HashMap::new(),
        extra: json!({}),
    }))
}

// ---------------------------------------------------------------------------
// Mail
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct MailRow {
    character_id: i64,
    mail_id: i64,
    from_id: Option<i64>,
    subject: String,
    timestamp: DateTime<Utc>,
    is_read: Option<bool>,
    recipients: sqlx::types::Json<Vec<(i64, String)>>,
    #[serde(skip)]
    total: i64,
}

async fn mail(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
    Query(q): Query<TabQuery>,
) -> Result<Json<Tab<MailRow>>, AdminError> {
    let db = &state.db;
    let (characters, ids) = open_tab(&state, &viewer, ip, id, "mail", "mail", q.character).await?;
    let page = page_of(q.page);
    let rows: Vec<MailRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT m.character_id, m.mail_id, m.from_id, m.subject, m.timestamp, m.is_read,
                m.recipients, COUNT(*) OVER () AS total
         FROM character_mail m
         WHERE m.character_id = ANY($1)
           AND ($3::text IS NULL OR m.subject ILIKE $3
                OR EXISTS (SELECT 1 FROM eve_entity_names n
                           WHERE n.id = m.from_id AND n.name ILIKE $3))
         ORDER BY m.timestamp DESC, m.mail_id DESC
         LIMIT {PAGE_SIZE} OFFSET $2"
    )))
    .bind(&ids)
    .bind(page * PAGE_SIZE)
    .bind(q.search())
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let total = rows.first().map(|r| r.total).unwrap_or(0);
    let mut who: BTreeSet<i64> = BTreeSet::new();
    for r in &rows {
        who.extend(r.from_id);
        // Mailing lists can't be named through ESI; the page shows them as a list.
        who.extend(
            r.recipients
                .0
                .iter()
                .filter(|(_, t)| t != "mailing_list")
                .map(|(i, _)| *i),
        );
    }
    let names = names_for(&state, who).await?;
    let leader = access(db, &viewer, id).await?.is_some();
    Ok(Json(Tab {
        characters,
        rows,
        total,
        page,
        names,
        types: HashMap::new(),
        extra: json!({ "opening_is_logged": leader }),
    }))
}

#[derive(Deserialize)]
struct EsiMailBody {
    body: Option<String>,
}

#[derive(Serialize)]
struct MailBody {
    mail_id: i64,
    text: String,
}

/// GET /accounts/{id}/mail/{character}/{mail_id}: the text of one mail, read from EVE now.
async fn mail_body(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path((id, character, mail_id)): Path<(Uuid, i64, i64)>,
) -> Result<Json<MailBody>, AdminError> {
    let db = &state.db;
    let leader_of = access(db, &viewer, id).await?;
    if !visible(db, id, "mail", leader_scope(&viewer, id))
        .await?
        .contains(&character)
    {
        return Err(not_found("Mail"));
    }
    let known: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM character_mail WHERE character_id = $1 AND mail_id = $2)",
    )
    .bind(character)
    .bind(mail_id)
    .fetch_one(db)
    .await
    .map_err(db_error)?;
    if !known {
        return Err(not_found("Mail"));
    }
    if !state.mail_read_throttle.allow(viewer.account_id) {
        return Err((
            StatusCode::TOO_MANY_REQUESTS,
            "Too many mail reads; wait a minute and try again".into(),
        ));
    }
    // Logged before the text is fetched, so a read can't happen without its record.
    if let Some(unit) = &leader_of {
        let mut tx = db.begin().await.map_err(db_error)?;
        audit(
            &mut tx,
            viewer.account_id,
            ip,
            "account.mail_read",
            "account",
            id,
            json!({ "character_id": character, "mail_id": mail_id, "as_leader_of": unit }),
        )
        .await?;
        tx.commit().await.map_err(db_error)?;
    }
    let token = tokens::access_token(&state, character).await.map_err(|_| {
        (
            StatusCode::BAD_GATEWAY,
            "Could not get this character's EVE login to read the mail".to_string(),
        )
    })?;
    let got: EsiMailBody = pilot::esi_get(
        &state,
        &format!("/characters/{character}/mail/{mail_id}"),
        Some(&token.token),
    )
    .await
    .map_err(|e| (StatusCode::BAD_GATEWAY, pilot::describe(&e)))?;
    Ok(Json(MailBody {
        mail_id,
        text: plain_text(got.body.as_deref().unwrap_or_default()),
    }))
}

/// EVE mail is HTML-like markup. Keeps the words and line breaks, drops every tag, so the page
/// shows it as plain text.
fn plain_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('>') else {
            rest = "";
            break;
        };
        let tag = rest[start + 1..start + end].trim().to_ascii_lowercase();
        if tag.starts_with("br") || tag == "/p" || tag.starts_with("p ") || tag == "p" {
            out.push('\n');
        }
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .trim()
        .to_string()
}

// ---------------------------------------------------------------------------
// Notifications
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct NotificationRow {
    character_id: i64,
    notification_id: i64,
    kind: String,
    sender_id: Option<i64>,
    sender_type: Option<String>,
    timestamp: DateTime<Utc>,
    is_read: Option<bool>,
    text: Option<String>,
    #[serde(skip)]
    total: i64,
}

async fn notifications(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
    Query(q): Query<TabQuery>,
) -> Result<Json<Tab<NotificationRow>>, AdminError> {
    let db = &state.db;
    let (characters, ids) = open_tab(
        &state,
        &viewer,
        ip,
        id,
        "notifications",
        "notifications",
        q.character,
    )
    .await?;
    let page = page_of(q.page);
    let rows: Vec<NotificationRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT character_id, notification_id, kind, sender_id, sender_type, timestamp, is_read,
                text, COUNT(*) OVER () AS total
         FROM character_notifications
         WHERE character_id = ANY($1) AND ($3::text IS NULL OR kind = $3)
         ORDER BY timestamp DESC, notification_id DESC
         LIMIT {PAGE_SIZE} OFFSET $2"
    )))
    .bind(&ids)
    .bind(page * PAGE_SIZE)
    .bind(q.filter())
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let kinds: Vec<(String, i64)> = sqlx::query_as(
        "SELECT kind, COUNT(*) FROM character_notifications WHERE character_id = ANY($1)
         GROUP BY kind ORDER BY COUNT(*) DESC, kind",
    )
    .bind(&ids)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let total = rows.first().map(|r| r.total).unwrap_or(0);
    let names = names_for(&state, rows.iter().filter_map(|r| r.sender_id)).await?;
    Ok(Json(Tab {
        characters,
        rows,
        total,
        page,
        names,
        types: HashMap::new(),
        extra: json!({ "kinds": kinds }),
    }))
}

// ---------------------------------------------------------------------------
// Contacts and standings
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct ContactRow {
    character_id: i64,
    /// The contact, or for NPC standings the agent, corporation or faction.
    other_id: i64,
    other_type: String,
    standing: f64,
    is_watched: bool,
    is_blocked: bool,
    #[serde(skip)]
    total: i64,
}

async fn contacts(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
    Query(q): Query<TabQuery>,
) -> Result<Json<Tab<ContactRow>>, AdminError> {
    let db = &state.db;
    let (characters, ids) =
        open_tab(&state, &viewer, ip, id, "contacts", "contacts", q.character).await?;
    let page = page_of(q.page);
    let standings = q.filter() == Some("standings");
    let sql = if standings {
        format!(
            "SELECT character_id, from_id AS other_id, from_type AS other_type, standing,
                    FALSE AS is_watched, FALSE AS is_blocked, COUNT(*) OVER () AS total
             FROM character_standings WHERE character_id = ANY($1)
             ORDER BY standing DESC, from_id LIMIT {PAGE_SIZE} OFFSET $2"
        )
    } else {
        format!(
            "SELECT character_id, contact_id AS other_id, contact_type AS other_type, standing,
                    is_watched, is_blocked, COUNT(*) OVER () AS total
             FROM character_contacts WHERE character_id = ANY($1)
             ORDER BY standing DESC, contact_id LIMIT {PAGE_SIZE} OFFSET $2"
        )
    };
    let rows: Vec<ContactRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(&ids)
        .bind(page * PAGE_SIZE)
        .fetch_all(db)
        .await
        .map_err(db_error)?;
    let counts: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM character_contacts WHERE character_id = ANY($1)),
                (SELECT COUNT(*) FROM character_contacts WHERE character_id = ANY($1) AND standing > 0),
                (SELECT COUNT(*) FROM character_contacts WHERE character_id = ANY($1) AND standing < 0),
                (SELECT COUNT(*) FROM character_standings WHERE character_id = ANY($1))",
    )
    .bind(&ids)
    .fetch_one(db)
    .await
    .map_err(db_error)?;
    let total = rows.first().map(|r| r.total).unwrap_or(0);
    let names = names_for(&state, rows.iter().map(|r| r.other_id)).await?;
    Ok(Json(Tab {
        characters,
        rows,
        total,
        page,
        names,
        types: HashMap::new(),
        extra: json!({
            "contacts": counts.0, "positive": counts.1, "negative": counts.2, "standings": counts.3,
        }),
    }))
}

// ---------------------------------------------------------------------------
// Kills and losses
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct KillRow {
    character_id: i64,
    killmail_id: i64,
    killmail_time: DateTime<Utc>,
    solar_system_id: i32,
    victim_character_id: Option<i64>,
    victim_corporation_id: Option<i64>,
    victim_alliance_id: Option<i64>,
    ship_type_id: i32,
    attackers: i32,
    final_blow: bool,
    value: Option<f64>,
    loss: bool,
    #[serde(skip)]
    total: i64,
}

/// Shown when the kills list cannot be read. No query text, ids, or other internals.
const KILLS_UNAVAILABLE: &str = "Killmails couldn't be loaded. Refresh the page to try again.";

/// `(final_blow_id = character_id)` is NULL when the final blow was an NPC or a structure.
/// `IS TRUE` makes that false, so sqlx can decode the column. A bare comparison fails the
/// whole tab with a database error as soon as one such killmail is on the page.
fn kill_rows_sql() -> String {
    format!(
        "SELECT ck.character_id, k.killmail_id, k.killmail_time, k.solar_system_id,
                k.victim_character_id, k.victim_corporation_id, k.victim_alliance_id,
                k.ship_type_id, k.attackers, (k.final_blow_id = ck.character_id) IS TRUE AS final_blow,
                k.value, (k.victim_character_id = ck.character_id) IS TRUE AS loss,
                COUNT(*) OVER () AS total
         FROM character_killmails ck JOIN killmails k USING (killmail_id)
         WHERE ck.character_id = ANY($1)
           AND ($3::bool IS NULL OR ((k.victim_character_id = ck.character_id) IS TRUE) = $3)
         ORDER BY k.killmail_time DESC, k.killmail_id DESC
         LIMIT {PAGE_SIZE} OFFSET $2"
    )
}

fn kills_unavailable(characters: Vec<i64>, page: i64, e: &sqlx::Error) -> Tab<KillRow> {
    tracing::error!(error = %e, "Killmail list failed");
    kills_unavailable_quiet(characters, page)
}

fn kills_unavailable_quiet(characters: Vec<i64>, page: i64) -> Tab<KillRow> {
    Tab {
        characters,
        rows: Vec::new(),
        total: 0,
        page,
        names: HashMap::new(),
        types: HashMap::new(),
        extra: json!({
            "kills": 0,
            "kills_value": 0.0,
            "losses": 0,
            "losses_value": 0.0,
            "not_read_yet": 0,
            "unavailable": KILLS_UNAVAILABLE,
        }),
    }
}

async fn kills(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
    Query(q): Query<TabQuery>,
) -> Result<Json<Tab<KillRow>>, AdminError> {
    let db = &state.db;
    let (characters, ids) =
        open_tab(&state, &viewer, ip, id, "kills", "killmails", q.character).await?;
    let page = page_of(q.page);
    let loss = match q.filter() {
        Some("kills") => Some(false),
        Some("losses") => Some(true),
        _ => None,
    };
    let rows: Vec<KillRow> = match sqlx::query_as(sqlx::AssertSqlSafe(kill_rows_sql()))
        .bind(&ids)
        .bind(page * PAGE_SIZE)
        .bind(loss)
        .fetch_all(db)
        .await
    {
        Ok(rows) => rows,
        Err(e) => return Ok(Json(kills_unavailable(characters, page, &e))),
    };
    let sums: (i64, f64, i64, f64, i64) = match sqlx::query_as(
        "SELECT COUNT(*) FILTER (WHERE NOT loss),
                COALESCE(SUM(value) FILTER (WHERE NOT loss), 0)::float8,
                COUNT(*) FILTER (WHERE loss),
                COALESCE(SUM(value) FILTER (WHERE loss), 0)::float8,
                (SELECT COUNT(*) FROM character_killmails ck WHERE ck.character_id = ANY($1)
                   AND NOT EXISTS (SELECT 1 FROM killmails k WHERE k.killmail_id = ck.killmail_id))
         FROM (SELECT DISTINCT k.killmail_id, k.value,
                      (k.victim_character_id = ck.character_id) IS TRUE AS loss
               FROM character_killmails ck JOIN killmails k USING (killmail_id)
               WHERE ck.character_id = ANY($1)) x",
    )
    .bind(&ids)
    .fetch_one(db)
    .await
    {
        Ok(sums) => sums,
        Err(e) => return Ok(Json(kills_unavailable(characters, page, &e))),
    };
    let total = rows.first().map(|r| r.total).unwrap_or(0);
    let mut who: BTreeSet<i64> = BTreeSet::new();
    for r in &rows {
        who.insert(i64::from(r.solar_system_id));
        who.extend(r.victim_character_id);
        who.extend(r.victim_corporation_id);
        who.extend(r.victim_alliance_id);
    }
    let names = match names_for(&state, who).await {
        Ok(names) => names,
        Err(_) => return Ok(Json(kills_unavailable_quiet(characters, page))),
    };
    let types = match types_for(&state, rows.iter().map(|r| r.ship_type_id)).await {
        Ok(types) => types,
        Err(_) => return Ok(Json(kills_unavailable_quiet(characters, page))),
    };
    Ok(Json(Tab {
        characters,
        rows,
        total,
        page,
        names,
        types,
        extra: json!({
            "kills": sums.0, "kills_value": sums.1, "losses": sums.2, "losses_value": sums.3,
            "not_read_yet": sums.4,
        }),
    }))
}

// ---------------------------------------------------------------------------
// History: employment history and the public record, from the daily public read
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct CharacterHistory {
    character_id: i64,
    birthday: Option<String>,
    security_status: Option<f64>,
    /// Newest first: (corporation_id, start_date, corporation since deleted).
    corporations: Vec<(i64, String, bool)>,
    fetched_at: Option<DateTime<Utc>>,
}

#[derive(Serialize)]
struct HistoryView {
    characters: Vec<CharacterHistory>,
    names: HashMap<i64, String>,
}

async fn history(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
    Query(q): Query<TabQuery>,
) -> Result<Json<HistoryView>, AdminError> {
    let db = &state.db;
    let leader_of = access(db, &viewer, id).await?;
    audit_view(&state, &viewer, ip, id, "history", &leader_of).await?;
    // Public data: every character of the account, whatever its switches.
    let rows: Vec<(i64, Option<Value>, Option<DateTime<Utc>>)> = sqlx::query_as(
        "SELECT c.character_id, s.data, s.fetched_at
         FROM characters c
         LEFT JOIN character_snapshots s ON s.character_id = c.character_id AND s.section = 'public'
         WHERE c.account_id = $1 AND ($2::bigint IS NULL OR c.character_id = $2)
         ORDER BY c.is_main DESC, c.character_name",
    )
    .bind(id)
    .bind(q.character)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let mut ids: BTreeSet<i64> = BTreeSet::new();
    let characters: Vec<CharacterHistory> = rows
        .into_iter()
        .map(|(character_id, data, fetched_at)| {
            let d = data.unwrap_or(Value::Null);
            let mut corporations: Vec<(i64, String, bool)> = d
                .get("history")
                .and_then(Value::as_array)
                .map(|h| {
                    h.iter()
                        .filter_map(|e| {
                            Some((
                                e.get("corporation_id")?.as_i64()?,
                                e.get("start_date")?.as_str()?.to_string(),
                                e.get("is_deleted")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false),
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default();
            corporations.sort_by(|a, b| b.1.cmp(&a.1));
            ids.extend(corporations.iter().map(|c| c.0));
            CharacterHistory {
                character_id,
                birthday: d
                    .get("birthday")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                security_status: d.get("security_status").and_then(Value::as_f64),
                corporations,
                fetched_at,
            }
        })
        .collect();
    let names = names_for(&state, ids).await?;
    Ok(Json(HistoryView { characters, names }))
}

#[cfg(test)]
mod tests {
    use super::plain_text;

    #[test]
    fn kill_failure_message_is_retryable() {
        let msg = super::KILLS_UNAVAILABLE;
        assert!(!msg.to_ascii_lowercase().contains("internal"));
        assert!(msg.to_ascii_lowercase().contains("refresh"));
    }

    /// A killmail whose final blow has no character (NPC, structure) used to fail the
    /// whole Kills tab: the comparison is NULL and sqlx will not decode that into bool.
    #[tokio::test]
    async fn null_final_blow_decodes_as_not_the_final_blow() {
        let Ok(url) = std::env::var("DATABASE_URL") else {
            eprintln!("DATABASE_URL not set; skipping");
            return;
        };
        let _lock = crate::exclusive_db_test(&url).await;
        let db = sqlx::PgPool::connect(&url).await.expect("connect");
        sqlx::migrate!("../../migrations")
            .run(&db)
            .await
            .expect("migrate");
        let cid: i64 = 9_100_000_041;
        let other: i64 = 9_100_000_042;
        let killmail_id: i64 = 9_000_000_000_041;
        let account: uuid::Uuid =
            sqlx::query_scalar("INSERT INTO accounts DEFAULT VALUES RETURNING id")
                .fetch_one(&db)
                .await
                .unwrap();
        sqlx::query("DELETE FROM characters WHERE character_id = ANY($1)")
            .bind([cid, other])
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO characters (character_id, account_id, character_name, owner_hash, is_main, corporation_id)
             VALUES ($1, $2, 'Example Pilot', 'h', TRUE, 9800000001)",
        )
        .bind(cid)
        .bind(account)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("DELETE FROM killmails WHERE killmail_id = $1")
            .bind(killmail_id)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO killmails (killmail_id, killmail_time, solar_system_id, victim_character_id,
                 victim_corporation_id, ship_type_id, attackers, final_blow_id, value)
             VALUES ($1, NOW(), 30999901, $2, 9800000002, 670, 2, NULL, 1000)",
        )
        .bind(killmail_id)
        .bind(other)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO character_killmails (character_id, killmail_id, killmail_hash)
             VALUES ($1, $2, 'example-hash')",
        )
        .bind(cid)
        .bind(killmail_id)
        .execute(&db)
        .await
        .unwrap();

        let rows: Vec<super::KillRow> = sqlx::query_as(sqlx::AssertSqlSafe(super::kill_rows_sql()))
            .bind([cid])
            .bind(0_i64)
            .bind(None::<bool>)
            .fetch_all(&db)
            .await
            .expect("a null final blow must not fail the kills query");
        let row = rows
            .iter()
            .find(|r| r.killmail_id == killmail_id)
            .expect("row");
        assert!(!row.final_blow);
        assert!(!row.loss);

        sqlx::query("DELETE FROM character_killmails WHERE character_id = $1")
            .bind(cid)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM killmails WHERE killmail_id = $1")
            .bind(killmail_id)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM characters WHERE character_id = $1")
            .bind(cid)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM accounts WHERE id = $1")
            .bind(account)
            .execute(&db)
            .await
            .unwrap();
    }

    #[test]
    fn mail_markup_becomes_plain_text() {
        let html = r#"<font size="12">Hi <a href="showinfo:1377//123">Sera</a>,<br>fleet at 19:00 &amp; bring <b>logi</b>.</font><br><br>o7"#;
        assert_eq!(
            plain_text(html),
            "Hi Sera,\nfleet at 19:00 & bring logi.\n\no7"
        );
        assert_eq!(plain_text("a &lt;b&gt; c"), "a <b> c");
        assert_eq!(plain_text("cut <off"), "cut");
    }
}
