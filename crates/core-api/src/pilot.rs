// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! The character page: what Sovrel knows about one character, collected from ESI (migration
//! 0012), and the same page as leadership's background-check view.
//!
//! - **Collection** (`sweep`, queue `esi.character.sweep`): each section is read for every
//!   character whose token grants its category, on its own interval. Only summaries are kept
//!   (totals, counts, the latest few items). A section whose scopes stop being usable (category
//!   switched off, token lost) is deleted at the next sweep, and at once when switched off.
//! - **Viewing** (`GET /api/v1/characters/{id}/profile`): the pilot sees their own characters.
//!   A leader of the unit the owner's main belongs to (or any unit above it) sees the page
//!   read-only, with the owner's other characters; every such view is written to the audit log.
//!   Anyone else gets 404. Sections whose category is off are never returned, stored or not.

use crate::{
    AppState,
    admin::{AdminError, audit, db_error, not_found},
    client_ip::ClientIp,
    scopes,
    session::{self, CurrentAccount},
    tokens::{self, RefreshError},
};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use esi_engine::client::{EsiError, EsiResponse};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use uuid::Uuid;

pub const SWEEP_QUEUE: &str = "esi.character.sweep";
/// Characters read per section per sweep, and ESI calls per sweep at most.
const PER_SECTION: i64 = 25;
/// Extra pages of 50 mail headers read per run, beyond the first.
const MAIL_PAGES: usize = 3;
/// Killmails read per character per run.
const KILLMAILS_PER_RUN: i64 = 25;
const MAX_CALLS_PER_SWEEP: usize = 300;

pub struct Section {
    pub key: &'static str,
    /// Scope category that feeds it; `None` for public data.
    pub category: Option<&'static str>,
    pub every_secs: f64,
}

pub const SECTIONS: &[Section] = &[
    Section {
        key: "public",
        category: None,
        every_secs: 86_400.0,
    },
    Section {
        key: "skills",
        category: Some("skills"),
        every_secs: 3_600.0,
    },
    Section {
        key: "location",
        category: Some("location"),
        every_secs: 900.0,
    },
    Section {
        key: "wallet",
        category: Some("wallet"),
        every_secs: 3_600.0,
    },
    Section {
        key: "assets",
        category: Some("assets"),
        every_secs: 21_600.0,
    },
    Section {
        key: "contracts",
        category: Some("contracts"),
        every_secs: 3_600.0,
    },
    Section {
        key: "mail",
        category: Some("mail"),
        every_secs: 3_600.0,
    },
    Section {
        key: "killmails",
        category: Some("killmails"),
        every_secs: 3_600.0,
    },
    Section {
        key: "contacts",
        category: Some("contacts"),
        every_secs: 21_600.0,
    },
    Section {
        key: "market",
        category: Some("market"),
        every_secs: 3_600.0,
    },
    Section {
        key: "notifications",
        category: Some("notifications"),
        every_secs: 3_600.0,
    },
];

fn section_scopes(s: &Section) -> Vec<String> {
    s.category
        .and_then(scopes::category)
        .map(|c| c.scopes.iter().map(|x| x.to_string()).collect())
        .unwrap_or_default()
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/characters/{id}/profile", get(profile))
        .route("/characters/{id}/refresh", post(refresh_now))
}

/// The stored sections a category feeds.
pub fn category_sections(category: &str) -> Vec<&'static str> {
    SECTIONS
        .iter()
        .filter(|s| s.category == Some(category))
        .map(|s| s.key)
        .collect()
}

/// Deletes the stored sections a category feeds (called when a pilot switches it off).
pub async fn forget_category<'e, E: sqlx::PgExecutor<'e>>(
    db: E,
    character_id: i64,
    category: &str,
) -> Result<(), sqlx::Error> {
    let keys = category_sections(category);
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "WITH s AS (DELETE FROM character_snapshots WHERE character_id = $1 AND section = ANY($2))
         {}SELECT 1",
        details::delete_ctes(category)
    )))
    .bind(character_id)
    .bind(&keys)
    .execute(db)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Collection
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct SweepReport {
    pub fetched: usize,
    pub failed: usize,
    pub removed: u64,
}

/// One unconditional GET (the cache key is never committed, so no `If-None-Match` is sent).
pub(crate) async fn esi_get<T: DeserializeOwned>(
    state: &AppState,
    path: &str,
    token: Option<&str>,
) -> Result<T, EsiError> {
    match state
        .esi
        .get_cached::<T>(path, &format!("pilot-nocache:{path}"), token, None)
        .await?
    {
        EsiResponse::Modified { data, .. } => Ok(data),
        EsiResponse::NotModified => Err(EsiError::ApiStatus(304, "unexpected 304".into())),
    }
}

pub(crate) async fn get_pages<T: DeserializeOwned>(
    state: &AppState,
    path: &str,
    token: &str,
) -> Result<Vec<T>, EsiError> {
    Ok(state
        .esi
        .get_all_x_pages::<T>(path, &format!("pilot-nocache:{path}"), Some(token), None)
        .await?
        .map(|p| p.items)
        .unwrap_or_default())
}

#[derive(Deserialize)]
struct PublicInfo {
    birthday: String,
    security_status: Option<f64>,
}
#[derive(Deserialize)]
struct HistoryEntry {
    corporation_id: i64,
    start_date: String,
    #[serde(default)]
    is_deleted: bool,
}
#[derive(Deserialize)]
struct Skills {
    skills: Vec<Skill>,
    total_sp: i64,
    unallocated_sp: Option<i64>,
}
#[derive(Deserialize)]
struct Skill {
    skill_id: i32,
    active_skill_level: i32,
    trained_skill_level: i32,
    skillpoints_in_skill: i64,
}
#[derive(Deserialize)]
struct QueueItem {
    skill_id: i32,
    finished_level: i32,
    queue_position: i32,
    start_date: Option<String>,
    finish_date: Option<String>,
    level_start_sp: Option<i64>,
    level_end_sp: Option<i64>,
    training_start_sp: Option<i64>,
}
#[derive(Deserialize)]
struct Clones {
    home_location: Option<CloneLocation>,
    #[serde(default)]
    jump_clones: Vec<JumpClone>,
    last_clone_jump_date: Option<String>,
}
#[derive(Deserialize)]
struct CloneLocation {
    location_id: i64,
}
#[derive(Deserialize)]
struct JumpClone {
    jump_clone_id: i64,
    location_id: i64,
    location_type: String,
    name: Option<String>,
    #[serde(default)]
    implants: Vec<i32>,
}
#[derive(Deserialize)]
struct Location {
    solar_system_id: i64,
    station_id: Option<i64>,
    structure_id: Option<i64>,
}
#[derive(Deserialize)]
struct Ship {
    ship_type_id: i32,
    ship_name: String,
}
#[derive(Deserialize)]
struct Online {
    online: bool,
    last_login: Option<String>,
    last_logout: Option<String>,
}
#[derive(Deserialize)]
struct Asset {
    item_id: i64,
    type_id: i32,
    location_id: i64,
    location_type: String,
    location_flag: String,
    quantity: i64,
    is_singleton: bool,
    #[serde(default)]
    is_blueprint_copy: bool,
}
#[derive(Deserialize)]
struct AssetName {
    item_id: i64,
    name: String,
}
#[derive(Deserialize)]
struct JournalEntry {
    id: i64,
    date: DateTime<Utc>,
    ref_type: String,
    amount: Option<f64>,
    balance: Option<f64>,
    first_party_id: Option<i64>,
    second_party_id: Option<i64>,
    #[serde(default)]
    description: String,
    reason: Option<String>,
    context_id: Option<i64>,
    context_id_type: Option<String>,
    tax: Option<f64>,
    tax_receiver_id: Option<i64>,
}
#[derive(Deserialize)]
struct Transaction {
    transaction_id: i64,
    date: DateTime<Utc>,
    type_id: i32,
    quantity: i32,
    unit_price: f64,
    client_id: i64,
    location_id: i64,
    is_buy: bool,
    is_personal: bool,
    journal_ref_id: Option<i64>,
}
#[derive(Deserialize)]
struct MarketPrice {
    type_id: i32,
    average_price: Option<f64>,
    adjusted_price: Option<f64>,
}
#[derive(Deserialize)]
struct Contract {
    contract_id: i64,
    #[serde(rename = "type")]
    kind: String,
    status: String,
    #[serde(default)]
    availability: String,
    issuer_id: i64,
    issuer_corporation_id: i64,
    assignee_id: Option<i64>,
    acceptor_id: Option<i64>,
    #[serde(default)]
    for_corporation: bool,
    date_issued: DateTime<Utc>,
    date_expired: Option<DateTime<Utc>>,
    date_accepted: Option<DateTime<Utc>>,
    date_completed: Option<DateTime<Utc>>,
    price: Option<f64>,
    reward: Option<f64>,
    collateral: Option<f64>,
    buyout: Option<f64>,
    volume: Option<f64>,
    title: Option<String>,
    start_location_id: Option<i64>,
    end_location_id: Option<i64>,
}
#[derive(Deserialize)]
struct MailRecipient {
    recipient_id: i64,
    recipient_type: String,
}
#[derive(Deserialize)]
struct Mail {
    mail_id: i64,
    subject: Option<String>,
    from: Option<i64>,
    timestamp: Option<DateTime<Utc>>,
    is_read: Option<bool>,
    #[serde(default)]
    labels: Vec<i32>,
    #[serde(default)]
    recipients: Vec<MailRecipient>,
}
#[derive(Deserialize)]
struct Kill {
    killmail_id: i64,
    killmail_hash: String,
}
#[derive(Deserialize)]
struct Contact {
    contact_id: i64,
    contact_type: String,
    standing: f64,
    #[serde(default)]
    is_watched: bool,
    #[serde(default)]
    is_blocked: bool,
}
#[derive(Deserialize)]
struct Standing {
    from_id: i64,
    from_type: String,
    standing: f64,
}
#[derive(Deserialize)]
struct MarketOrder {
    order_id: i64,
    type_id: i32,
    region_id: i32,
    location_id: i64,
    #[serde(default)]
    is_buy_order: bool,
    price: f64,
    volume_total: i32,
    volume_remain: i32,
    issued: DateTime<Utc>,
    duration: i32,
    /// Only on finished orders: expired | cancelled.
    state: Option<String>,
    escrow: Option<f64>,
    #[serde(default)]
    is_corporation: bool,
}
#[derive(Deserialize)]
struct Notification {
    notification_id: i64,
    #[serde(rename = "type")]
    kind: String,
    sender_id: Option<i64>,
    sender_type: Option<String>,
    timestamp: DateTime<Utc>,
    is_read: Option<bool>,
    text: Option<String>,
}
#[derive(Deserialize)]
struct KillmailDetail {
    killmail_id: i64,
    killmail_time: DateTime<Utc>,
    solar_system_id: i32,
    victim: KillVictim,
    #[serde(default)]
    attackers: Vec<KillAttacker>,
}
#[derive(Deserialize)]
struct KillVictim {
    character_id: Option<i64>,
    corporation_id: Option<i64>,
    alliance_id: Option<i64>,
    ship_type_id: i32,
    #[serde(default)]
    items: Vec<KillItem>,
}
#[derive(Deserialize)]
struct KillItem {
    item_type_id: i32,
    quantity_destroyed: Option<i64>,
    quantity_dropped: Option<i64>,
    #[serde(default)]
    items: Vec<KillItem>,
}
#[derive(Deserialize)]
struct KillAttacker {
    character_id: Option<i64>,
    corporation_id: Option<i64>,
    alliance_id: Option<i64>,
    #[serde(default)]
    final_blow: bool,
}

/// Reads one section from ESI and returns its summary.
async fn collect(
    state: &AppState,
    id: i64,
    section: &str,
    token: Option<&str>,
) -> Result<Value, EsiError> {
    let t = || token.unwrap_or_default();
    Ok(match section {
        "public" => {
            let info: PublicInfo = esi_get(state, &format!("/characters/{id}"), None).await?;
            let history: Vec<HistoryEntry> =
                esi_get(state, &format!("/characters/{id}/corporationhistory"), None).await?;
            json!({
                "birthday": info.birthday,
                "security_status": info.security_status,
                "history": history.iter().map(|h| json!({
                    "corporation_id": h.corporation_id, "start_date": h.start_date,
                    "is_deleted": h.is_deleted,
                })).collect::<Vec<_>>(),
            })
        }
        "skills" => {
            let skills: Skills =
                esi_get(state, &format!("/characters/{id}/skills"), Some(t())).await?;
            let queue: Vec<QueueItem> =
                esi_get(state, &format!("/characters/{id}/skillqueue"), Some(t())).await?;
            let clones: Clones =
                esi_get(state, &format!("/characters/{id}/clones"), Some(t())).await?;
            let implants: Vec<i32> =
                esi_get(state, &format!("/characters/{id}/implants"), Some(t())).await?;
            let mut queue = queue;
            queue.sort_by_key(|q| q.queue_position);
            details::store_skills(&state.db, id, &skills, &queue, &clones)
                .await
                .map_err(EsiError::Db)?;
            skills_snapshot(&skills, &queue, &clones, &implants)
        }
        "location" => {
            let loc: Location =
                esi_get(state, &format!("/characters/{id}/location"), Some(t())).await?;
            let ship: Ship = esi_get(state, &format!("/characters/{id}/ship"), Some(t())).await?;
            let online: Online =
                esi_get(state, &format!("/characters/{id}/online"), Some(t())).await?;
            json!({
                "solar_system_id": loc.solar_system_id,
                "station_id": loc.station_id,
                "structure_id": loc.structure_id,
                "ship_type_id": ship.ship_type_id,
                "ship_name": ship.ship_name,
                "online": online.online,
                "last_login": online.last_login,
                "last_logout": online.last_logout,
            })
        }
        "wallet" => {
            let balance: f64 =
                esi_get(state, &format!("/characters/{id}/wallet"), Some(t())).await?;
            let journal: Vec<JournalEntry> =
                get_pages(state, &format!("/characters/{id}/wallet/journal"), t()).await?;
            let transactions: Vec<Transaction> = esi_get(
                state,
                &format!("/characters/{id}/wallet/transactions"),
                Some(t()),
            )
            .await?;
            details::store_wallet(&state.db, id, &journal, &transactions)
                .await
                .map_err(EsiError::Db)?;
            json!({ "balance": balance })
        }
        "assets" => {
            let assets: Vec<Asset> =
                get_pages(state, &format!("/characters/{id}/assets"), t()).await?;
            let types = asset_types(state, &assets).await;
            let names = asset_names(state, id, t(), &assets, &types).await;
            details::store_assets(&state.db, id, &assets, &names)
                .await
                .map_err(EsiError::Db)?;
            assets_summary(&assets, &types)
        }
        "contracts" => {
            let mut list: Vec<Contract> =
                get_pages(state, &format!("/characters/{id}/contracts"), t()).await?;
            list.sort_by_key(|a| std::cmp::Reverse(a.date_issued));
            details::store_contracts(&state.db, id, &list)
                .await
                .map_err(EsiError::Db)?;
            json!({
                "total": list.len(),
                "outstanding": list.iter().filter(|c| c.status == "outstanding").count(),
                "recent": list.iter().take(5).map(|c| json!({
                    "type": c.kind, "status": c.status, "date_issued": c.date_issued,
                    "price": c.price, "title": c.title,
                })).collect::<Vec<_>>(),
            })
        }
        "mail" => {
            // ESI gives 50 headers at a time, newest first; read back a few pages.
            let mut mail: Vec<Mail> =
                esi_get(state, &format!("/characters/{id}/mail"), Some(t())).await?;
            let mut last = mail.len();
            for _ in 0..MAIL_PAGES {
                let Some(oldest) = mail.iter().map(|m| m.mail_id).min().filter(|_| last == 50)
                else {
                    break;
                };
                let more: Vec<Mail> = esi_get(
                    state,
                    &format!("/characters/{id}/mail?last_mail_id={oldest}"),
                    Some(t()),
                )
                .await?;
                last = more.len();
                mail.extend(more);
            }
            mail.sort_by_key(|a| std::cmp::Reverse(a.timestamp));
            details::store_mail(&state.db, id, &mail)
                .await
                .map_err(EsiError::Db)?;
            json!({
                "recent_count": mail.len(),
                "unread": mail.iter().filter(|m| m.is_read == Some(false)).count(),
                "recent": mail.iter().take(5).map(|m| json!({
                    "subject": m.subject, "from": m.from, "timestamp": m.timestamp,
                })).collect::<Vec<_>>(),
            })
        }
        "killmails" => {
            let kills: Vec<Kill> =
                get_pages(state, &format!("/characters/{id}/killmails/recent"), t()).await?;
            details::store_kills(&state.db, id, &kills)
                .await
                .map_err(EsiError::Db)?;
            read_killmails(state, id).await?;
            json!({ "recent_count": kills.len() })
        }
        "contacts" => {
            let contacts: Vec<Contact> =
                get_pages(state, &format!("/characters/{id}/contacts"), t()).await?;
            let standings: Vec<Standing> =
                esi_get(state, &format!("/characters/{id}/standings"), Some(t())).await?;
            details::store_contacts(&state.db, id, &contacts, &standings)
                .await
                .map_err(EsiError::Db)?;
            json!({
                "contacts": contacts.len(),
                "positive": contacts.iter().filter(|c| c.standing > 0.0).count(),
                "negative": contacts.iter().filter(|c| c.standing < 0.0).count(),
                "npc_standings": standings.len(),
                "npc_negative": standings.iter().filter(|s| s.standing < 0.0).count(),
            })
        }
        "market" => {
            let open: Vec<MarketOrder> =
                esi_get(state, &format!("/characters/{id}/orders"), Some(t())).await?;
            let done: Vec<MarketOrder> =
                get_pages(state, &format!("/characters/{id}/orders/history"), t()).await?;
            details::store_orders(&state.db, id, &open, &done)
                .await
                .map_err(EsiError::Db)?;
            json!({
                "open": open.len(),
                "buy_escrow": open.iter().filter_map(|o| o.escrow).sum::<f64>(),
                "sell_value": open.iter().filter(|o| !o.is_buy_order)
                    .map(|o| o.price * f64::from(o.volume_remain)).sum::<f64>(),
            })
        }
        "notifications" => {
            let list: Vec<Notification> =
                esi_get(state, &format!("/characters/{id}/notifications"), Some(t())).await?;
            details::store_notifications(&state.db, id, &list)
                .await
                .map_err(EsiError::Db)?;
            json!({
                "recent_count": list.len(),
                "unread": list.iter().filter(|n| n.is_read != Some(true)).count(),
            })
        }
        other => return Err(EsiError::ApiStatus(0, format!("unknown section {other}"))),
    })
}

/// Reads one killmail by ID and hash (public) and stores it, for SRP claims pasted as a link.
pub(crate) async fn fetch_killmail(state: &AppState, id: i64, hash: &str) -> Result<(), EsiError> {
    let km: KillmailDetail = esi_get(state, &format!("/killmails/{id}/{hash}"), None).await?;
    if km.killmail_id != id {
        return Err(EsiError::ApiStatus(404, String::new()));
    }
    Ok(details::store_killmail(&state.db, &km).await?)
}

/// Reads killmails this character is on that Sovrel hasn't read yet (public, never change).
/// A few per run, so a pilot with a long history doesn't use up the ESI budget at once.
async fn read_killmails(state: &AppState, id: i64) -> Result<(), EsiError> {
    let todo: Vec<(i64, String)> = sqlx::query_as(
        "SELECT ck.killmail_id, ck.killmail_hash FROM character_killmails ck
         WHERE ck.character_id = $1
           AND NOT EXISTS (SELECT 1 FROM killmails k
                           WHERE k.killmail_id = ck.killmail_id AND k.parties IS NOT NULL)
         ORDER BY ck.killmail_id DESC LIMIT $2",
    )
    .bind(id)
    .bind(KILLMAILS_PER_RUN)
    .fetch_all(&state.db)
    .await
    .map_err(EsiError::Db)?;
    for (kid, hash) in todo {
        // One bad killmail must not fail the section or hide the ones that did load.
        match esi_get::<KillmailDetail>(state, &format!("/killmails/{kid}/{hash}"), None).await {
            Ok(km) => {
                if let Err(e) = details::store_killmail(&state.db, &km).await {
                    tracing::error!(killmail_id = kid, error = %e, "Killmail not stored");
                }
            }
            Err(e) => {
                tracing::warn!(killmail_id = kid, status = %esi_status(&e), "Killmail not read");
            }
        }
    }
    Ok(())
}

/// A status suitable for logs. The ESI body and the killmail hash stay out of the line.
fn esi_status(e: &EsiError) -> String {
    match e {
        EsiError::ApiStatus(code, _) => code.to_string(),
        EsiError::TokenInvalid => "token rejected".into(),
        EsiError::Http(_) => "request failed".into(),
        EsiError::Db(_) => "database".into(),
        EsiError::PagesUnstable(_) => "pages unstable".into(),
    }
}

/// Summary stored for the skills section. `implants` is the active clone
/// (`GET /characters/{id}/implants/`), not the implants fitted to jump clones.
fn skills_snapshot(
    skills: &Skills,
    queue: &[QueueItem],
    clones: &Clones,
    implants: &[i32],
) -> Value {
    json!({
        "total_sp": skills.total_sp,
        "unallocated_sp": skills.unallocated_sp.unwrap_or(0),
        "skills": skills.skills.iter().map(|s| [i64::from(s.skill_id), i64::from(s.active_skill_level), s.skillpoints_in_skill]).collect::<Vec<_>>(),
        "queue_length": queue.len(),
        "queue": queue.iter().take(10).map(|q| json!({
            "skill_id": q.skill_id, "level": q.finished_level, "finish_date": q.finish_date,
        })).collect::<Vec<_>>(),
        "queue_ends": queue.iter().filter_map(|q| q.finish_date.clone()).max(),
        "home_location_id": clones.home_location.as_ref().map(|h| h.location_id),
        "jump_clones": clones.jump_clones.iter().map(|j| json!({
            "location_id": j.location_id, "implants": j.implants.len(),
        })).collect::<Vec<_>>(),
        "last_clone_jump": clones.last_clone_jump_date,
        "implants": implants,
    })
}

type Types = HashMap<i32, esi_engine::names::TypeName>;

/// Types of the assembled items (ships and containers are always singletons).
async fn asset_types(state: &AppState, assets: &[Asset]) -> Types {
    let type_ids: Vec<i32> = assets
        .iter()
        .filter(|a| a.is_singleton)
        .map(|a| a.type_id)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    state
        .names
        .resolve_types(&type_ids)
        .await
        .unwrap_or_default()
}

fn is_ship(types: &Types, type_id: i32) -> bool {
    types.get(&type_id).and_then(|t| t.category_name.as_deref()) == Some("Ship")
}

fn is_container(types: &Types, type_id: i32) -> bool {
    types
        .get(&type_id)
        .and_then(|t| t.group_name.as_deref())
        .is_some_and(|g| g.contains("Container"))
}

/// The pilot's names for their ships and containers. A nicety: on any error, no names.
async fn asset_names(
    state: &AppState,
    id: i64,
    token: &str,
    assets: &[Asset],
    types: &Types,
) -> HashMap<i64, String> {
    let ids: Vec<i64> = assets
        .iter()
        .filter(|a| a.is_singleton && (is_ship(types, a.type_id) || is_container(types, a.type_id)))
        .map(|a| a.item_id)
        .collect();
    let mut out = HashMap::new();
    for chunk in ids.chunks(1000) {
        match state
            .esi
            .post_json::<_, Vec<AssetName>>(
                &format!("/characters/{id}/assets/names"),
                chunk,
                Some(token),
            )
            .await
        {
            Ok(names) => out.extend(
                names
                    .into_iter()
                    .filter(|n| !n.name.is_empty() && n.name != "None")
                    .map(|n| (n.item_id, n.name)),
            ),
            Err(e) => {
                tracing::debug!(character_id = id, error = %e, "Asset names not read");
                break;
            }
        }
    }
    out
}

fn assets_summary(assets: &[Asset], types: &Types) -> Value {
    let ships = assets
        .iter()
        .filter(|a| a.is_singleton && is_ship(types, a.type_id))
        .count();
    // Top-level places (stations, structures, space), by number of item stacks there.
    let mut places: HashMap<i64, usize> = HashMap::new();
    for a in assets
        .iter()
        .filter(|a| a.location_type != "item" || a.location_flag == "Hangar")
    {
        *places.entry(a.location_id).or_default() += 1;
    }
    let mut top: Vec<(i64, usize)> = places.iter().map(|(k, v)| (*k, *v)).collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    json!({
        "stacks": assets.len(),
        "items": assets.iter().map(|a| a.quantity.max(1)).sum::<i64>(),
        "ships": ships,
        "places": places.len(),
        "top_places": top.iter().take(5).map(|(id, n)| json!({ "location_id": id, "stacks": n })).collect::<Vec<_>>(),
    })
}

async fn store(
    state: &AppState,
    id: i64,
    section: &str,
    result: Result<Value, String>,
) -> Result<(), String> {
    let (data, error) = match result {
        Ok(v) => (Some(v), None),
        Err(e) => (None, Some(e)),
    };
    // A failed read keeps the last good data and records why.
    sqlx::query(
        "INSERT INTO character_snapshots (character_id, section, data, error, fetched_at)
         VALUES ($1, $2, $3, $4, NOW())
         ON CONFLICT (character_id, section) DO UPDATE SET
             data = COALESCE(EXCLUDED.data, character_snapshots.data),
             error = EXCLUDED.error, fetched_at = NOW()",
    )
    .bind(id)
    .bind(section)
    .bind(data)
    .bind(error)
    .execute(&state.db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn describe(e: &EsiError) -> String {
    match e {
        EsiError::TokenInvalid => {
            "EVE refused access (the scope may have been removed at EVE)".into()
        }
        EsiError::ApiStatus(code, _) => format!("EVE's API returned {code}"),
        EsiError::Http(err) => {
            tracing::warn!(error = %err, "ESI request failed");
            "EVE could not be reached. Try again.".into()
        }
        EsiError::Db(err) => {
            tracing::error!(error = %err, "ESI result was not stored");
            "Something went wrong reading EVE data. Try again.".into()
        }
        EsiError::PagesUnstable(_) => "EVE's answer kept changing. Try again.".into(),
    }
}

pub async fn sweep(state: &AppState) -> Result<SweepReport, String> {
    let mut report = SweepReport::default();
    let db = &state.db;
    let mut calls = 0usize;

    report.removed += details::expire(db).await.map_err(|e| e.to_string())?;
    if let Err(e) = refresh_prices(state).await {
        tracing::warn!(error = %e, "Market prices not refreshed");
    }

    for section in SECTIONS {
        let scopes = section_scopes(section);
        if section.category.is_some() {
            // Forget data whose scopes are no longer usable.
            report.removed += sqlx::query(
                "DELETE FROM character_snapshots s
                 WHERE s.section = $1 AND NOT EXISTS (
                     SELECT 1 FROM esi_tokens t
                     WHERE t.character_id = s.character_id
                       AND t.status IN ('valid', 'missing_scopes')
                       AND t.granted_scopes @> $2)",
            )
            .bind(section.key)
            .bind(&scopes)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?
            .rows_affected();
            report.removed += details::forget_unusable(db, section.key, &scopes)
                .await
                .map_err(|e| e.to_string())?;
        }

        let due: Vec<i64> = sqlx::query_scalar(
            "SELECT c.character_id
             FROM characters c
             LEFT JOIN esi_tokens t USING (character_id)
             LEFT JOIN character_snapshots s
                    ON s.character_id = c.character_id AND s.section = $1
             WHERE ($2::text[] = '{}'
                    OR (t.status IN ('valid', 'missing_scopes') AND t.granted_scopes @> $2))
               AND NOT EXISTS (
                   SELECT 1 FROM accounts a
                   WHERE a.id = c.account_id AND a.blacklisted_at IS NOT NULL)
               AND (s.fetched_at IS NULL OR s.fetched_at < NOW() - make_interval(secs => $3))
             ORDER BY s.fetched_at NULLS FIRST
             LIMIT $4",
        )
        .bind(section.key)
        .bind(&scopes)
        .bind(section.every_secs)
        .bind(PER_SECTION)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;

        for id in due {
            if calls >= MAX_CALLS_PER_SWEEP {
                return Ok(report);
            }
            if state.esi_limiter.error_budget_low().await {
                return Err("ESI error budget is low".into());
            }
            calls += 4;
            let token = if section.category.is_some() {
                match tokens::access_token(state, id).await {
                    Ok(t) => Some(t),
                    // The token is gone; the next sweep's cleanup drops the data.
                    Err(
                        RefreshError::Revoked(_)
                        | RefreshError::OwnerChanged
                        | RefreshError::NoToken,
                    ) => continue,
                    Err(RefreshError::Transient(e)) => {
                        report.failed += 1;
                        tracing::warn!(character_id = id, error = %e, "No token for the character sweep");
                        continue;
                    }
                }
            } else {
                None
            };
            let result = collect(
                state,
                id,
                section.key,
                token.as_ref().map(|t| t.token.as_str()),
            )
            .await
            .map_err(|e| describe(&e));
            if result.is_err() {
                report.failed += 1;
            } else {
                report.fetched += 1;
            }
            store(state, id, section.key, result).await?;
        }
    }
    Ok(report)
}

/// CCP's average prices, for asset values. One public call, at most once a day.
async fn refresh_prices(state: &AppState) -> Result<(), String> {
    let fresh: bool = sqlx::query_scalar(
        "SELECT COALESCE(MAX(updated_at) > NOW() - INTERVAL '23 hours', FALSE) FROM market_prices",
    )
    .fetch_one(&state.db)
    .await
    .map_err(|e| e.to_string())?;
    if fresh || state.esi_limiter.error_budget_low().await {
        return Ok(());
    }
    let prices: Vec<MarketPrice> = esi_get(state, "/markets/prices", None)
        .await
        .map_err(|e| describe(&e))?;
    let (ids, avg, adj): (Vec<i32>, Vec<Option<f64>>, Vec<Option<f64>>) = prices
        .iter()
        .map(|p| (p.type_id, p.average_price, p.adjusted_price))
        .fold((vec![], vec![], vec![]), |mut acc, (a, b, c)| {
            acc.0.push(a);
            acc.1.push(b);
            acc.2.push(c);
            acc
        });
    sqlx::query(
        "INSERT INTO market_prices (type_id, average_price, adjusted_price, updated_at)
         SELECT *, NOW() FROM UNNEST($1::int[], $2::float8[], $3::float8[])
         ON CONFLICT (type_id) DO UPDATE SET average_price = EXCLUDED.average_price,
             adjusted_price = EXCLUDED.adjusted_price, updated_at = NOW()",
    )
    .bind(&ids)
    .bind(&avg)
    .bind(&adj)
    .execute(&state.db)
    .await
    .map_err(|e| e.to_string())?;
    tracing::info!(types = ids.len(), "Market prices refreshed");
    Ok(())
}

// ---------------------------------------------------------------------------
// Detail rows (migration 0015): what the account overview lists
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) use details::TABLES as DETAIL_TABLES;

mod details {
    use super::*;
    use sqlx::PgPool;

    /// Retention for the journal, transactions and SP history.
    pub const KEEP_DAYS: i32 = 180;

    /// Tables a category feeds, beyond its summary.
    pub const TABLES: &[(&str, &[&str])] = &[
        (
            "skills",
            &[
                "character_skills",
                "character_skill_queue",
                "character_sp_history",
                "character_jump_clones",
            ],
        ),
        ("assets", &["character_assets"]),
        ("wallet", &["wallet_journal", "wallet_transactions"]),
        ("contracts", &["character_contracts"]),
        ("mail", &["character_mail"]),
        ("killmails", &["character_killmails"]),
        ("contacts", &["character_contacts", "character_standings"]),
        ("market", &["character_market_orders"]),
        ("notifications", &["character_notifications"]),
    ];

    fn tables(category: &str) -> &'static [&'static str] {
        TABLES
            .iter()
            .find(|(c, _)| *c == category)
            .map(|(_, t)| *t)
            .unwrap_or(&[])
    }

    /// `d0 AS (DELETE ... WHERE character_id = $1), ...` for one statement (table names are
    /// constants, never input).
    pub fn delete_ctes(category: &str) -> String {
        tables(category)
            .iter()
            .enumerate()
            .map(|(i, t)| format!(", d{i} AS (DELETE FROM {t} WHERE character_id = $1) "))
            .collect()
    }

    /// Drops the rows of characters whose token no longer grants the section's scopes.
    pub async fn forget_unusable(
        db: &PgPool,
        category: &str,
        scopes: &[String],
    ) -> Result<u64, sqlx::Error> {
        let mut removed = 0;
        for t in tables(category) {
            removed += sqlx::query(sqlx::AssertSqlSafe(format!(
                "DELETE FROM {t} d WHERE NOT EXISTS (
                     SELECT 1 FROM esi_tokens k
                     WHERE k.character_id = d.character_id
                       AND k.status IN ('valid', 'missing_scopes')
                       AND k.granted_scopes @> $1)"
            )))
            .bind(scopes)
            .execute(db)
            .await?
            .rows_affected();
        }
        Ok(removed)
    }

    /// Deletes journal, transactions, SP history, mail, notifications and finished contracts
    /// and orders older than KEEP_DAYS. Killmails are public and kept.
    pub async fn expire(db: &PgPool) -> Result<u64, sqlx::Error> {
        let mut n = 0;
        for q in [
            "DELETE FROM wallet_journal WHERE date < NOW() - make_interval(days => $1)",
            "DELETE FROM wallet_transactions WHERE date < NOW() - make_interval(days => $1)",
            "DELETE FROM character_sp_history WHERE day < CURRENT_DATE - $1",
            "DELETE FROM character_mail WHERE timestamp < NOW() - make_interval(days => $1)",
            "DELETE FROM character_notifications WHERE timestamp < NOW() - make_interval(days => $1)",
            "DELETE FROM character_contracts WHERE date_issued < NOW() - make_interval(days => $1)
                 AND status NOT IN ('outstanding', 'in_progress')",
            "DELETE FROM character_market_orders WHERE issued < NOW() - make_interval(days => $1)
                 AND state <> 'open'",
        ] {
            n += sqlx::query(q)
                .bind(KEEP_DAYS)
                .execute(db)
                .await?
                .rows_affected();
        }
        Ok(n)
    }

    fn ts(s: &Option<String>) -> Option<DateTime<Utc>> {
        s.as_deref().and_then(|s| s.parse().ok())
    }

    pub async fn store_skills(
        db: &PgPool,
        id: i64,
        skills: &Skills,
        queue: &[QueueItem],
        clones: &Clones,
    ) -> Result<(), sqlx::Error> {
        let mut tx = db.begin().await?;
        sqlx::query("DELETE FROM character_skills WHERE character_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO character_skills (character_id, skill_id, trained_level, active_level, skillpoints)
             SELECT $1, * FROM UNNEST($2::int[], $3::smallint[], $4::smallint[], $5::bigint[])",
        )
        .bind(id)
        .bind(skills.skills.iter().map(|s| s.skill_id).collect::<Vec<_>>())
        .bind(skills.skills.iter().map(|s| s.trained_skill_level as i16).collect::<Vec<_>>())
        .bind(skills.skills.iter().map(|s| s.active_skill_level as i16).collect::<Vec<_>>())
        .bind(skills.skills.iter().map(|s| s.skillpoints_in_skill).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;

        sqlx::query("DELETE FROM character_skill_queue WHERE character_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO character_skill_queue (character_id, queue_position, skill_id, finished_level,
                 start_date, finish_date, level_start_sp, level_end_sp, training_start_sp)
             SELECT $1, * FROM UNNEST($2::int[], $3::int[], $4::smallint[], $5::timestamptz[],
                 $6::timestamptz[], $7::bigint[], $8::bigint[], $9::bigint[])",
        )
        .bind(id)
        .bind(queue.iter().map(|q| q.queue_position).collect::<Vec<_>>())
        .bind(queue.iter().map(|q| q.skill_id).collect::<Vec<_>>())
        .bind(queue.iter().map(|q| q.finished_level as i16).collect::<Vec<_>>())
        .bind(queue.iter().map(|q| ts(&q.start_date)).collect::<Vec<_>>())
        .bind(queue.iter().map(|q| ts(&q.finish_date)).collect::<Vec<_>>())
        .bind(queue.iter().map(|q| q.level_start_sp).collect::<Vec<_>>())
        .bind(queue.iter().map(|q| q.level_end_sp).collect::<Vec<_>>())
        .bind(queue.iter().map(|q| q.training_start_sp).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;

        sqlx::query("DELETE FROM character_jump_clones WHERE character_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        for j in &clones.jump_clones {
            sqlx::query(
                "INSERT INTO character_jump_clones
                     (character_id, jump_clone_id, location_id, location_type, name, implants)
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(id)
            .bind(j.jump_clone_id)
            .bind(j.location_id)
            .bind(&j.location_type)
            .bind(j.name.as_deref().filter(|n| !n.is_empty()))
            .bind(&j.implants)
            .execute(&mut *tx)
            .await?;
        }

        sqlx::query(
            "INSERT INTO character_sp_history (character_id, day, total_sp, unallocated_sp)
             VALUES ($1, CURRENT_DATE, $2, $3)
             ON CONFLICT (character_id, day) DO UPDATE SET
                 total_sp = EXCLUDED.total_sp, unallocated_sp = EXCLUDED.unallocated_sp",
        )
        .bind(id)
        .bind(skills.total_sp)
        .bind(skills.unallocated_sp.unwrap_or(0))
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    }

    /// The station, structure or system an item is in: follows ships and containers up.
    pub fn roots(assets: &[Asset]) -> Vec<i64> {
        let parent: HashMap<i64, (i64, &str)> = assets
            .iter()
            .map(|a| (a.item_id, (a.location_id, a.location_type.as_str())))
            .collect();
        assets
            .iter()
            .map(|a| {
                let mut loc = a.location_id;
                // Bounded: nesting is a few levels deep; a cycle in bad data must not hang.
                for _ in 0..16 {
                    match parent.get(&loc) {
                        Some((up, _)) => loc = *up,
                        None => break,
                    }
                }
                loc
            })
            .collect()
    }

    pub async fn store_assets(
        db: &PgPool,
        id: i64,
        assets: &[Asset],
        names: &HashMap<i64, String>,
    ) -> Result<(), sqlx::Error> {
        let roots = roots(assets);
        let mut tx = db.begin().await?;
        sqlx::query("DELETE FROM character_assets WHERE character_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO character_assets (character_id, item_id, type_id, quantity, location_id,
                 location_type, location_flag, is_singleton, is_blueprint_copy, root_location_id, name)
             SELECT $1, * FROM UNNEST($2::bigint[], $3::int[], $4::bigint[], $5::bigint[], $6::text[],
                 $7::text[], $8::bool[], $9::bool[], $10::bigint[], $11::text[])
             ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(assets.iter().map(|a| a.item_id).collect::<Vec<_>>())
        .bind(assets.iter().map(|a| a.type_id).collect::<Vec<_>>())
        .bind(assets.iter().map(|a| a.quantity).collect::<Vec<_>>())
        .bind(assets.iter().map(|a| a.location_id).collect::<Vec<_>>())
        .bind(assets.iter().map(|a| a.location_type.as_str()).collect::<Vec<_>>())
        .bind(assets.iter().map(|a| a.location_flag.as_str()).collect::<Vec<_>>())
        .bind(assets.iter().map(|a| a.is_singleton).collect::<Vec<_>>())
        .bind(assets.iter().map(|a| a.is_blueprint_copy).collect::<Vec<_>>())
        .bind(&roots)
        .bind(assets.iter().map(|a| names.get(&a.item_id).cloned()).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    }

    /// Adds new journal entries and transactions; existing ones never change.
    pub async fn store_wallet(
        db: &PgPool,
        id: i64,
        journal: &[JournalEntry],
        transactions: &[Transaction],
    ) -> Result<(), sqlx::Error> {
        let mut tx = db.begin().await?;
        sqlx::query(
            "INSERT INTO wallet_journal (character_id, ref_id, date, ref_type, amount, balance,
                 first_party_id, second_party_id, description, reason, context_id, context_id_type,
                 tax, tax_receiver_id)
             SELECT $1, * FROM UNNEST($2::bigint[], $3::timestamptz[], $4::text[], $5::float8[],
                 $6::float8[], $7::bigint[], $8::bigint[], $9::text[], $10::text[], $11::bigint[],
                 $12::text[], $13::float8[], $14::bigint[])
             ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(journal.iter().map(|j| j.id).collect::<Vec<_>>())
        .bind(journal.iter().map(|j| j.date).collect::<Vec<_>>())
        .bind(
            journal
                .iter()
                .map(|j| j.ref_type.as_str())
                .collect::<Vec<_>>(),
        )
        .bind(journal.iter().map(|j| j.amount).collect::<Vec<_>>())
        .bind(journal.iter().map(|j| j.balance).collect::<Vec<_>>())
        .bind(journal.iter().map(|j| j.first_party_id).collect::<Vec<_>>())
        .bind(
            journal
                .iter()
                .map(|j| j.second_party_id)
                .collect::<Vec<_>>(),
        )
        .bind(
            journal
                .iter()
                .map(|j| j.description.as_str())
                .collect::<Vec<_>>(),
        )
        .bind(
            journal
                .iter()
                .map(|j| j.reason.as_deref())
                .collect::<Vec<_>>(),
        )
        .bind(journal.iter().map(|j| j.context_id).collect::<Vec<_>>())
        .bind(
            journal
                .iter()
                .map(|j| j.context_id_type.as_deref())
                .collect::<Vec<_>>(),
        )
        .bind(journal.iter().map(|j| j.tax).collect::<Vec<_>>())
        .bind(
            journal
                .iter()
                .map(|j| j.tax_receiver_id)
                .collect::<Vec<_>>(),
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO wallet_transactions (character_id, transaction_id, date, type_id, quantity,
                 unit_price, client_id, location_id, is_buy, is_personal, journal_ref_id)
             SELECT $1, * FROM UNNEST($2::bigint[], $3::timestamptz[], $4::int[], $5::int[],
                 $6::float8[], $7::bigint[], $8::bigint[], $9::bool[], $10::bool[], $11::bigint[])
             ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(transactions.iter().map(|t| t.transaction_id).collect::<Vec<_>>())
        .bind(transactions.iter().map(|t| t.date).collect::<Vec<_>>())
        .bind(transactions.iter().map(|t| t.type_id).collect::<Vec<_>>())
        .bind(transactions.iter().map(|t| t.quantity).collect::<Vec<_>>())
        .bind(transactions.iter().map(|t| t.unit_price).collect::<Vec<_>>())
        .bind(transactions.iter().map(|t| t.client_id).collect::<Vec<_>>())
        .bind(transactions.iter().map(|t| t.location_id).collect::<Vec<_>>())
        .bind(transactions.iter().map(|t| t.is_buy).collect::<Vec<_>>())
        .bind(transactions.iter().map(|t| t.is_personal).collect::<Vec<_>>())
        .bind(transactions.iter().map(|t| t.journal_ref_id).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    }

    /// Replaces the character's contracts with what ESI lists now (it lists recent ones only;
    /// older finished ones stay until they expire).
    pub async fn store_contracts(
        db: &PgPool,
        id: i64,
        list: &[Contract],
    ) -> Result<(), sqlx::Error> {
        let c = || list.iter();
        sqlx::query(
            "INSERT INTO character_contracts (character_id, contract_id, kind, status, availability,
                 issuer_id, issuer_corporation_id, assignee_id, acceptor_id, for_corporation,
                 date_issued, date_expired, date_accepted, date_completed, price, reward,
                 collateral, buyout, volume, title, start_location_id, end_location_id)
             SELECT $1, * FROM UNNEST($2::bigint[], $3::text[], $4::text[], $5::text[],
                 $6::bigint[], $7::bigint[], $8::bigint[], $9::bigint[], $10::bool[],
                 $11::timestamptz[], $12::timestamptz[], $13::timestamptz[], $14::timestamptz[],
                 $15::float8[], $16::float8[], $17::float8[], $18::float8[], $19::float8[],
                 $20::text[], $21::bigint[], $22::bigint[])
             ON CONFLICT (character_id, contract_id) DO UPDATE SET
                 status = EXCLUDED.status, acceptor_id = EXCLUDED.acceptor_id,
                 date_accepted = EXCLUDED.date_accepted, date_completed = EXCLUDED.date_completed,
                 updated_at = NOW()",
        )
        .bind(id)
        .bind(c().map(|x| x.contract_id).collect::<Vec<_>>())
        .bind(c().map(|x| x.kind.as_str()).collect::<Vec<_>>())
        .bind(c().map(|x| x.status.as_str()).collect::<Vec<_>>())
        .bind(c().map(|x| x.availability.as_str()).collect::<Vec<_>>())
        .bind(c().map(|x| x.issuer_id).collect::<Vec<_>>())
        .bind(c().map(|x| x.issuer_corporation_id).collect::<Vec<_>>())
        .bind(c().map(|x| x.assignee_id.filter(|a| *a != 0)).collect::<Vec<_>>())
        .bind(c().map(|x| x.acceptor_id.filter(|a| *a != 0)).collect::<Vec<_>>())
        .bind(c().map(|x| x.for_corporation).collect::<Vec<_>>())
        .bind(c().map(|x| x.date_issued).collect::<Vec<_>>())
        .bind(c().map(|x| x.date_expired).collect::<Vec<_>>())
        .bind(c().map(|x| x.date_accepted).collect::<Vec<_>>())
        .bind(c().map(|x| x.date_completed).collect::<Vec<_>>())
        .bind(c().map(|x| x.price).collect::<Vec<_>>())
        .bind(c().map(|x| x.reward).collect::<Vec<_>>())
        .bind(c().map(|x| x.collateral).collect::<Vec<_>>())
        .bind(c().map(|x| x.buyout).collect::<Vec<_>>())
        .bind(c().map(|x| x.volume).collect::<Vec<_>>())
        .bind(c().map(|x| x.title.as_deref().filter(|t| !t.is_empty())).collect::<Vec<_>>())
        .bind(c().map(|x| x.start_location_id).collect::<Vec<_>>())
        .bind(c().map(|x| x.end_location_id).collect::<Vec<_>>())
        .execute(db)
        .await?;
        Ok(())
    }

    /// Adds new mail headers and updates read state and labels of known ones.
    pub async fn store_mail(db: &PgPool, id: i64, mail: &[Mail]) -> Result<(), sqlx::Error> {
        let mail: Vec<&Mail> = mail.iter().filter(|m| m.timestamp.is_some()).collect();
        let m = || mail.iter();
        sqlx::query(
            "INSERT INTO character_mail (character_id, mail_id, from_id, subject, timestamp,
                 is_read, labels, recipients)
             SELECT $1, u.mail_id, u.from_id, u.subject, u.ts, u.is_read,
                    COALESCE((SELECT array_agg(x::int) FROM jsonb_array_elements_text(u.labels) x), '{}'),
                    u.recipients
             FROM UNNEST($2::bigint[], $3::bigint[], $4::text[], $5::timestamptz[], $6::bool[],
                         $7::jsonb[], $8::jsonb[])
                  AS u(mail_id, from_id, subject, ts, is_read, labels, recipients)
             ON CONFLICT (character_id, mail_id) DO UPDATE SET
                 is_read = EXCLUDED.is_read, labels = EXCLUDED.labels",
        )
        .bind(id)
        .bind(m().map(|x| x.mail_id).collect::<Vec<_>>())
        .bind(m().map(|x| x.from).collect::<Vec<_>>())
        .bind(m().map(|x| x.subject.clone().unwrap_or_default()).collect::<Vec<_>>())
        .bind(m().map(|x| x.timestamp).collect::<Vec<_>>())
        .bind(m().map(|x| x.is_read).collect::<Vec<_>>())
        .bind(m().map(|x| json!(x.labels)).collect::<Vec<_>>())
        .bind(
            m().map(|x| {
                json!(x
                    .recipients
                    .iter()
                    .map(|r| json!([r.recipient_id, r.recipient_type]))
                    .collect::<Vec<_>>())
            })
            .collect::<Vec<_>>(),
        )
        .execute(db)
        .await?;
        Ok(())
    }

    pub async fn store_notifications(
        db: &PgPool,
        id: i64,
        list: &[Notification],
    ) -> Result<(), sqlx::Error> {
        let n = || list.iter();
        sqlx::query(
            "INSERT INTO character_notifications (character_id, notification_id, kind, sender_id,
                 sender_type, timestamp, is_read, text)
             SELECT $1, * FROM UNNEST($2::bigint[], $3::text[], $4::bigint[], $5::text[],
                 $6::timestamptz[], $7::bool[], $8::text[])
             ON CONFLICT (character_id, notification_id) DO UPDATE SET is_read = EXCLUDED.is_read",
        )
        .bind(id)
        .bind(n().map(|x| x.notification_id).collect::<Vec<_>>())
        .bind(n().map(|x| x.kind.as_str()).collect::<Vec<_>>())
        .bind(n().map(|x| x.sender_id).collect::<Vec<_>>())
        .bind(n().map(|x| x.sender_type.as_deref()).collect::<Vec<_>>())
        .bind(n().map(|x| x.timestamp).collect::<Vec<_>>())
        .bind(n().map(|x| x.is_read).collect::<Vec<_>>())
        .bind(n().map(|x| x.text.as_deref()).collect::<Vec<_>>())
        .execute(db)
        .await?;
        Ok(())
    }

    /// Replaces the contact list and NPC standings.
    pub async fn store_contacts(
        db: &PgPool,
        id: i64,
        contacts: &[Contact],
        standings: &[Standing],
    ) -> Result<(), sqlx::Error> {
        let mut tx = db.begin().await?;
        sqlx::query("DELETE FROM character_contacts WHERE character_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO character_contacts (character_id, contact_id, contact_type, standing,
                 is_watched, is_blocked)
             SELECT $1, * FROM UNNEST($2::bigint[], $3::text[], $4::float8[], $5::bool[], $6::bool[])
             ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(contacts.iter().map(|c| c.contact_id).collect::<Vec<_>>())
        .bind(contacts.iter().map(|c| c.contact_type.as_str()).collect::<Vec<_>>())
        .bind(contacts.iter().map(|c| c.standing).collect::<Vec<_>>())
        .bind(contacts.iter().map(|c| c.is_watched).collect::<Vec<_>>())
        .bind(contacts.iter().map(|c| c.is_blocked).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM character_standings WHERE character_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO character_standings (character_id, from_id, from_type, standing)
             SELECT $1, * FROM UNNEST($2::bigint[], $3::text[], $4::float8[])
             ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(standings.iter().map(|s| s.from_id).collect::<Vec<_>>())
        .bind(
            standings
                .iter()
                .map(|s| s.from_type.as_str())
                .collect::<Vec<_>>(),
        )
        .bind(standings.iter().map(|s| s.standing).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    }

    /// Open orders are upserted; finished ones (history) too, so an order that closed moves
    /// from open to its final state.
    pub async fn store_orders(
        db: &PgPool,
        id: i64,
        open: &[MarketOrder],
        done: &[MarketOrder],
    ) -> Result<(), sqlx::Error> {
        let all: Vec<(&MarketOrder, &str)> = open
            .iter()
            .map(|o| (o, "open"))
            .chain(
                done.iter()
                    .map(|o| (o, o.state.as_deref().unwrap_or("expired"))),
            )
            .collect();
        let o = || all.iter();
        let mut tx = db.begin().await?;
        // Orders no longer open and not in the history yet: EVE closed them since the last read.
        sqlx::query(
            "UPDATE character_market_orders SET state = 'expired', updated_at = NOW()
             WHERE character_id = $1 AND state = 'open' AND NOT (order_id = ANY($2))",
        )
        .bind(id)
        .bind(open.iter().map(|o| o.order_id).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO character_market_orders (character_id, order_id, type_id, region_id,
                 location_id, is_buy_order, price, volume_total, volume_remain, issued, duration,
                 state, escrow, is_corporation)
             SELECT $1, * FROM UNNEST($2::bigint[], $3::int[], $4::int[], $5::bigint[], $6::bool[],
                 $7::float8[], $8::int[], $9::int[], $10::timestamptz[], $11::int[], $12::text[],
                 $13::float8[], $14::bool[])
             ON CONFLICT (character_id, order_id) DO UPDATE SET
                 price = EXCLUDED.price, volume_remain = EXCLUDED.volume_remain,
                 state = EXCLUDED.state, escrow = EXCLUDED.escrow, updated_at = NOW()",
        )
        .bind(id)
        .bind(o().map(|(x, _)| x.order_id).collect::<Vec<_>>())
        .bind(o().map(|(x, _)| x.type_id).collect::<Vec<_>>())
        .bind(o().map(|(x, _)| x.region_id).collect::<Vec<_>>())
        .bind(o().map(|(x, _)| x.location_id).collect::<Vec<_>>())
        .bind(o().map(|(x, _)| x.is_buy_order).collect::<Vec<_>>())
        .bind(o().map(|(x, _)| x.price).collect::<Vec<_>>())
        .bind(o().map(|(x, _)| x.volume_total).collect::<Vec<_>>())
        .bind(o().map(|(x, _)| x.volume_remain).collect::<Vec<_>>())
        .bind(o().map(|(x, _)| x.issued).collect::<Vec<_>>())
        .bind(o().map(|(x, _)| x.duration).collect::<Vec<_>>())
        .bind(o().map(|(_, s)| *s).collect::<Vec<_>>())
        .bind(o().map(|(x, _)| x.escrow).collect::<Vec<_>>())
        .bind(o().map(|(x, _)| x.is_corporation).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    }

    pub async fn store_kills(db: &PgPool, id: i64, kills: &[Kill]) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO character_killmails (character_id, killmail_id, killmail_hash)
             SELECT $1, * FROM UNNEST($2::bigint[], $3::text[]) ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(kills.iter().map(|k| k.killmail_id).collect::<Vec<_>>())
        .bind(
            kills
                .iter()
                .map(|k| k.killmail_hash.as_str())
                .collect::<Vec<_>>(),
        )
        .execute(db)
        .await?;
        Ok(())
    }

    /// Every type on the killmail with its quantity: the ship, then items (nested ones too).
    pub fn kill_types(km: &KillmailDetail) -> Vec<(i32, i64)> {
        fn walk(items: &[KillItem], out: &mut Vec<(i32, i64)>) {
            for i in items {
                let q = i.quantity_destroyed.unwrap_or(0) + i.quantity_dropped.unwrap_or(0);
                out.push((i.item_type_id, q));
                walk(&i.items, out);
            }
        }
        let mut out = vec![(km.victim.ship_type_id, 1)];
        walk(&km.victim.items, &mut out);
        out
    }

    pub async fn store_killmail(db: &PgPool, km: &KillmailDetail) -> Result<(), sqlx::Error> {
        let types = kill_types(km);
        let value: Option<f64> = sqlx::query_scalar(
            "SELECT SUM(u.q * COALESCE(p.average_price, 0))::float8
             FROM UNNEST($1::int[], $2::bigint[]) AS u(t, q)
             LEFT JOIN market_prices p ON p.type_id = u.t",
        )
        .bind(types.iter().map(|(t, _)| *t).collect::<Vec<_>>())
        .bind(types.iter().map(|(_, q)| *q).collect::<Vec<_>>())
        .fetch_one(db)
        .await?;
        let attackers: Vec<i64> = km.attackers.iter().filter_map(|a| a.character_id).collect();
        // Each attacker's corporation and alliance as they were on the kill (Reporter's checks).
        let parties = serde_json::json!(
            km.attackers
                .iter()
                .map(|a| [a.character_id, a.corporation_id, a.alliance_id])
                .collect::<Vec<_>>()
        );
        sqlx::query(
            "INSERT INTO killmails (killmail_id, killmail_time, solar_system_id,
                 victim_character_id, victim_corporation_id, victim_alliance_id, ship_type_id,
                 attackers, attacker_ids, final_blow_id, value, parties)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
             ON CONFLICT (killmail_id) DO UPDATE SET parties = EXCLUDED.parties
             WHERE killmails.parties IS NULL",
        )
        .bind(km.killmail_id)
        .bind(km.killmail_time)
        .bind(km.solar_system_id)
        .bind(km.victim.character_id)
        .bind(km.victim.corporation_id)
        .bind(km.victim.alliance_id)
        .bind(km.victim.ship_type_id)
        .bind(km.attackers.len() as i32)
        .bind(&attackers)
        .bind(
            km.attackers
                .iter()
                .find(|a| a.final_blow)
                .and_then(|a| a.character_id),
        )
        .bind(value)
        .bind(parties)
        .execute(db)
        .await?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// GET /api/v1/characters/{id}/profile
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
pub(crate) struct CharacterRow {
    pub character_id: i64,
    pub character_name: String,
    pub is_main: bool,
    pub corporation_id: i64,
    pub alliance_id: Option<i64>,
    #[serde(skip)]
    pub account_id: Uuid,
    pub token_status: Option<String>,
    #[serde(skip)]
    pub granted_scopes: Vec<String>,
    #[serde(skip)]
    pub restricted: Vec<String>,
    /// Categories the pilot declined to share for this character.
    #[serde(skip)]
    pub declined: Vec<String>,
}

pub(crate) use details::KEEP_DAYS;

/// Whether a section can be shown for a character: `on`, `off` (switched off by the pilot),
/// `no_token`, `not_granted`, `declined` (the pilot said not now) or `not_requested` (the
/// org has the category off).
pub(crate) fn section_state(key: &str, character: &CharacterRow, enabled: &[&str]) -> &'static str {
    let cat = SECTIONS
        .iter()
        .find(|s| s.key == key)
        .and_then(|s| s.category)
        .and_then(scopes::category);
    match cat {
        None => "on",
        Some(c) if character.restricted.iter().any(|r| r == c.key) => "off",
        // A lost token reads nothing; what it read before goes at the next sweep.
        Some(_)
            if !matches!(
                character.token_status.as_deref(),
                Some("valid" | "missing_scopes")
            ) =>
        {
            "no_token"
        }
        Some(c)
            if c.scopes
                .iter()
                .all(|x| character.granted_scopes.iter().any(|g| g == x)) =>
        {
            "on"
        }
        Some(c) if !enabled.contains(&c.key) => "not_requested",
        Some(c) if character.declined.iter().any(|d| d == c.key) => "declined",
        Some(_) => "not_granted",
    }
}

#[derive(Serialize)]
struct SectionView {
    key: &'static str,
    /// The category's label, what it reads and who sees it (`None` for public data).
    category: Option<scopes::CategoryView>,
    /// on | off (switched off by the pilot) | no_token | not_granted | declined | not_requested (the org has it off)
    state: &'static str,
    fetched_at: Option<DateTime<Utc>>,
    error: Option<String>,
    data: Option<Value>,
}

#[derive(Serialize)]
struct Profile {
    /// The owner's account, for the account overview.
    account_id: Uuid,
    character: CharacterRow,
    /// The viewer owns this character.
    own: bool,
    /// Set when a leader is viewing: the unit through which they may.
    viewing_as_leader_of: Option<String>,
    /// The owner's characters (main first), for the owner and for leaders.
    characters: Vec<CharacterRow>,
    sections: Vec<SectionView>,
    names: HashMap<i64, String>,
    types: HashMap<i32, TypeView>,
    /// A player structure is on this page and the character has not granted structure names.
    structure_scope_missing: bool,
}

#[derive(Serialize)]
struct TypeView {
    name: String,
    group: Option<String>,
}

#[derive(sqlx::FromRow)]
struct Stored {
    section: String,
    data: Option<Value>,
    fetched_at: DateTime<Utc>,
    error: Option<String>,
}

pub(crate) const CHARACTER_COLS: &str = "c.character_id, c.character_name, c.is_main, c.corporation_id, c.alliance_id,
       c.account_id, t.status::text AS token_status,
       COALESCE(t.granted_scopes, '{}') AS granted_scopes,
       ARRAY(SELECT r.category FROM scope_restrictions r WHERE r.character_id = c.character_id) AS restricted,
       ARRAY(SELECT a.category FROM scope_answers a
             WHERE a.character_id = c.character_id AND a.answer = 'declined') AS declined";

async fn profile(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
) -> Result<Json<Profile>, AdminError> {
    let db = &state.db;
    let character: CharacterRow = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {CHARACTER_COLS} FROM characters c LEFT JOIN esi_tokens t USING (character_id)
         WHERE c.character_id = $1"
    )))
    .bind(id)
    .fetch_optional(db)
    .await
    .map_err(db_error)?
    .ok_or_else(|| not_found("Character"))?;

    let own = character.account_id == account.account_id;
    let leader_of = crate::account::access(db, &account, character.account_id)
        .await
        .map_err(|_| not_found("Character"))?;
    if !own {
        let mut tx = db.begin().await.map_err(db_error)?;
        audit(
            &mut tx,
            account.account_id,
            ip,
            "character.profile_viewed",
            "character",
            id,
            json!({ "as_leader_of": leader_of, "owner_account_id": character.account_id }),
        )
        .await?;
        tx.commit().await.map_err(db_error)?;
    }

    let characters: Vec<CharacterRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {CHARACTER_COLS} FROM characters c LEFT JOIN esi_tokens t USING (character_id)
         WHERE c.account_id = $1 ORDER BY c.is_main DESC, c.character_name"
    )))
    .bind(character.account_id)
    .fetch_all(db)
    .await
    .map_err(db_error)?;

    let stored: Vec<Stored> = sqlx::query_as(
        "SELECT section, data, fetched_at, error FROM character_snapshots WHERE character_id = $1",
    )
    .bind(id)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let stored: HashMap<String, Stored> =
        stored.into_iter().map(|r| (r.section.clone(), r)).collect();
    let enabled = scopes::enabled_categories(db).await.map_err(db_error)?;

    let mut sections = Vec::new();
    for s in SECTIONS {
        let cat = s.category.and_then(scopes::category);
        let st = section_state(s.key, &character, &enabled);
        let (data, fetched_at, error) = match (st, stored.get(s.key)) {
            ("on", Some(r)) => (r.data.clone(), Some(r.fetched_at), r.error.clone()),
            _ => (None, None, None),
        };
        sections.push(SectionView {
            key: s.key,
            category: cat.map(scopes::CategoryView::from),
            state: st,
            fetched_at,
            error,
            data,
        });
    }

    // Names for everything the page shows.
    let mut ids: BTreeSet<i64> = BTreeSet::new();
    let mut type_ids: BTreeSet<i32> = BTreeSet::new();
    for c in &characters {
        ids.insert(c.corporation_id);
        ids.extend(c.alliance_id);
    }
    for s in &sections {
        let Some(d) = &s.data else { continue };
        collect_ids(s.key, d, &mut ids, &mut type_ids);
    }
    let ids: Vec<i64> = ids.into_iter().filter(|i| *i > 0).collect();
    let mut names: HashMap<i64, String> = state
        .names
        .resolve(&ids)
        .await
        .map_err(db_error)?
        .into_iter()
        .map(|(k, v)| (k, v.name))
        .collect();
    let places = structure_places(id, &sections);
    let structure_scope_missing =
        crate::account::resolve_structure_names(&state, &mut names, &places).await?;
    let type_ids: Vec<i32> = type_ids.into_iter().collect();
    let types = state
        .names
        .resolve_types(&type_ids)
        .await
        .map_err(db_error)?
        .into_iter()
        .map(|(k, v)| {
            (
                k,
                TypeView {
                    name: v.name,
                    group: v.group_name,
                },
            )
        })
        .collect();

    Ok(Json(Profile {
        account_id: character.account_id,
        character,
        own,
        viewing_as_leader_of: leader_of,
        characters,
        sections,
        names,
        types,
        structure_scope_missing,
    }))
}

/// Structure locations on the profile, with the solar system when the character is docked there.
fn structure_places(
    character_id: i64,
    sections: &[SectionView],
) -> Vec<crate::account::StructurePlace> {
    let mut places = Vec::new();
    let mut docked: Option<(i64, i64)> = None;
    for s in sections {
        let Some(d) = &s.data else { continue };
        if s.key == "location" {
            docked = d
                .get("structure_id")
                .and_then(Value::as_i64)
                .zip(d.get("solar_system_id").and_then(Value::as_i64));
            if let Some((structure, system)) = docked {
                places.push(crate::account::StructurePlace {
                    character_id,
                    structure_id: structure,
                    solar_system_id: Some(system),
                });
            }
        }
        if s.key == "skills" {
            if let Some(home) = d.get("home_location_id").and_then(Value::as_i64) {
                places.push(crate::account::StructurePlace {
                    character_id,
                    structure_id: home,
                    solar_system_id: None,
                });
            }
            if let Some(jumps) = d.get("jump_clones").and_then(Value::as_array) {
                for j in jumps {
                    if let Some(location) = j.get("location_id").and_then(Value::as_i64) {
                        places.push(crate::account::StructurePlace {
                            character_id,
                            structure_id: location,
                            solar_system_id: None,
                        });
                    }
                }
            }
        }
    }
    if let Some((structure, system)) = docked {
        for place in &mut places {
            if place.structure_id == structure {
                place.solar_system_id = Some(system);
            }
        }
    }
    places
}

fn collect_ids(section: &str, d: &Value, ids: &mut BTreeSet<i64>, types: &mut BTreeSet<i32>) {
    let num = |v: &Value| v.as_i64();
    let arr = |v: &Value, k: &str| {
        v.get(k)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    match section {
        "public" => {
            for h in arr(d, "history") {
                ids.extend(h.get("corporation_id").and_then(num));
            }
        }
        "skills" => {
            for s in arr(d, "skills") {
                types.extend(s.get(0).and_then(num).map(|x| x as i32));
            }
            for q in arr(d, "queue") {
                types.extend(q.get("skill_id").and_then(num).map(|x| x as i32));
            }
            for i in arr(d, "implants") {
                types.extend(num(&i).map(|x| x as i32));
            }
            ids.extend(d.get("home_location_id").and_then(num));
            for j in arr(d, "jump_clones") {
                ids.extend(j.get("location_id").and_then(num));
            }
        }
        "location" => {
            for k in ["solar_system_id", "station_id"] {
                ids.extend(d.get(k).and_then(num));
            }
            types.extend(d.get("ship_type_id").and_then(num).map(|x| x as i32));
        }
        "assets" => {
            for p in arr(d, "top_places") {
                ids.extend(p.get("location_id").and_then(num));
            }
        }
        "mail" => {
            for m in arr(d, "recent") {
                ids.extend(m.get("from").and_then(num));
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// POST /api/v1/characters/{id}/refresh — the pilot asks for fresh data now
// ---------------------------------------------------------------------------

async fn refresh_now(
    State(state): State<AppState>,
    account: CurrentAccount,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let owned: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM characters WHERE character_id = $1 AND account_id = $2)",
    )
    .bind(id)
    .bind(account.account_id)
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    if !owned {
        return Err(not_found("Character"));
    }
    // Mark every section due, then make sure a sweep runs soon. At most once a minute.
    sqlx::query(
        "UPDATE character_snapshots SET fetched_at = '-infinity'
         WHERE character_id = $1 AND fetched_at < NOW() - INTERVAL '1 minute'",
    )
    .bind(id)
    .execute(&state.db)
    .await
    .map_err(db_error)?;
    if let Err(e) =
        esi_engine::worker::enqueue_unless_waiting(&state.db, SWEEP_QUEUE, "standard", 3).await
    {
        tracing::warn!(error = %e, "Could not queue the character sweep");
    }
    Ok(StatusCode::ACCEPTED)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overview_counts_the_active_clone_not_jump_clone_implants() {
        let skills = Skills {
            skills: vec![],
            total_sp: 0,
            unallocated_sp: None,
        };
        let clones = Clones {
            home_location: Some(CloneLocation {
                location_id: 1_000_000_000_001,
            }),
            jump_clones: vec![JumpClone {
                jump_clone_id: 1,
                location_id: 1_000_000_000_002,
                location_type: "structure".into(),
                name: None,
                implants: vec![1, 2, 3],
            }],
            last_clone_jump_date: None,
        };
        let summary = skills_snapshot(&skills, &[], &clones, &[]);
        assert_eq!(summary["implants"].as_array().map(Vec::len), Some(0));
        assert_eq!(summary["jump_clones"][0]["implants"], 3);
    }

    #[test]
    fn database_errors_are_not_returned_to_the_client() {
        let msg = describe(&EsiError::Db(sqlx::Error::RowNotFound));
        assert!(!msg.contains("RowNotFound"));
        assert!(!msg.to_lowercase().contains("sql"));
        assert!(msg.to_lowercase().contains("try again"));
    }

    #[test]
    fn skills_stay_readable_without_the_structure_scope() {
        let character = CharacterRow {
            character_id: 9_100_000_001,
            character_name: "Example Pilot".into(),
            is_main: true,
            corporation_id: 9_800_000_001,
            alliance_id: None,
            account_id: Uuid::nil(),
            token_status: Some("valid".into()),
            granted_scopes: vec![
                "esi-skills.read_skills.v1".into(),
                "esi-skills.read_skillqueue.v1".into(),
                "esi-clones.read_clones.v1".into(),
                "esi-clones.read_implants.v1".into(),
            ],
            restricted: vec![],
            declined: vec![],
        };
        assert_eq!(section_state("skills", &character, &["skills"]), "on");
    }

    #[test]
    fn every_section_category_exists() {
        for s in SECTIONS {
            if let Some(c) = s.category {
                assert!(scopes::category(c).is_some(), "{c}");
            }
        }
    }

    #[test]
    fn ids_are_collected_for_names() {
        let (mut ids, mut types) = (BTreeSet::new(), BTreeSet::new());
        collect_ids(
            "skills",
            &json!({ "skills": [[3300, 5, 256000]], "queue": [{ "skill_id": 3301 }],
                     "implants": [9941], "home_location_id": 60003760,
                     "jump_clones": [{ "location_id": 60008494 }] }),
            &mut ids,
            &mut types,
        );
        assert_eq!(types, BTreeSet::from([3300, 3301, 9941]));
        assert_eq!(ids, BTreeSet::from([60003760, 60008494]));
    }

    fn asset(item_id: i64, location_id: i64, location_type: &str) -> Asset {
        Asset {
            item_id,
            type_id: 34,
            location_id,
            location_type: location_type.into(),
            location_flag: "Hangar".into(),
            quantity: 1,
            is_singleton: true,
            is_blueprint_copy: false,
        }
    }

    #[test]
    fn items_find_their_station_through_ships_and_containers() {
        let assets = [
            asset(1, 60003760, "station"),       // a ship in a station hangar
            asset(2, 1, "item"),                 // a container in its cargo
            asset(3, 2, "item"),                 // an item in the container
            asset(4, 1_035_000_000_000, "item"), // in a structure (not an asset itself)
            asset(5, 30000142, "solar_system"),  // in space
        ];
        assert_eq!(
            details::roots(&assets),
            vec![60003760, 60003760, 60003760, 1_035_000_000_000, 30000142]
        );
        // A cycle in bad data ends instead of hanging.
        let cycle = [asset(7, 8, "item"), asset(8, 7, "item")];
        assert_eq!(details::roots(&cycle).len(), 2);
    }

    #[tokio::test]
    async fn detail_rows_are_kept_180_days_and_dropped_when_switched_off() {
        let Ok(url) = std::env::var("DATABASE_URL") else {
            eprintln!("DATABASE_URL not set; skipping");
            return;
        };
        let _lock = crate::exclusive_db_test(&url).await;
        let db = sqlx::PgPool::connect(&url).await.unwrap();
        sqlx::migrate!("../../migrations").run(&db).await.unwrap();
        let cid: i64 = 3_100_000_000 + i64::from(rand::random::<u32>() % 1_000_000);
        let acc: Uuid = sqlx::query_scalar("INSERT INTO accounts DEFAULT VALUES RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO characters (character_id, account_id, character_name, owner_hash, is_main, corporation_id)
             VALUES ($1, $2, $3, 'h', TRUE, 98000001)",
        )
        .bind(cid)
        .bind(acc)
        .bind(format!("detail-test-{cid}"))
        .execute(&db)
        .await
        .unwrap();
        let wallet_scopes = section_scopes(SECTIONS.iter().find(|s| s.key == "wallet").unwrap());
        sqlx::query(
            "INSERT INTO esi_tokens (character_id, encrypted_refresh_token, nonce, granted_scopes)
             VALUES ($1, decode('00', 'hex'), decode('00', 'hex'), $2)",
        )
        .bind(cid)
        .bind(&wallet_scopes)
        .execute(&db)
        .await
        .unwrap();

        let entry = |id: i64, days_ago: i64| JournalEntry {
            id,
            date: Utc::now() - chrono::Duration::days(days_ago),
            ref_type: "player_donation".into(),
            amount: Some(1_000_000.0),
            balance: Some(5_000_000.0),
            first_party_id: Some(90000001),
            second_party_id: Some(cid),
            description: "gift".into(),
            reason: None,
            context_id: None,
            context_id_type: None,
            tax: None,
            tax_receiver_id: None,
        };
        details::store_wallet(&db, cid, &[entry(1, 1), entry(2, 200)], &[])
            .await
            .unwrap();
        // Stored twice: nothing is duplicated.
        details::store_wallet(&db, cid, &[entry(1, 1)], &[])
            .await
            .unwrap();
        let count = || async {
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM wallet_journal WHERE character_id = $1",
            )
            .bind(cid)
            .fetch_one(&db)
            .await
            .unwrap()
        };
        assert_eq!(count().await, 2);
        details::expire(&db).await.unwrap();
        assert_eq!(count().await, 1, "older than 180 days goes");

        // Still granted: the sweep's cleanup keeps it.
        details::forget_unusable(&db, "wallet", &wallet_scopes)
            .await
            .unwrap();
        assert_eq!(count().await, 1);
        // Switched off: gone at once, with the summary.
        forget_category(&db, cid, "wallet").await.unwrap();
        assert_eq!(count().await, 0);

        // Token lost: the next sweep drops what is left.
        details::store_wallet(&db, cid, &[entry(3, 1)], &[])
            .await
            .unwrap();
        sqlx::query("UPDATE esi_tokens SET status = 'revoked' WHERE character_id = $1")
            .bind(cid)
            .execute(&db)
            .await
            .unwrap();
        details::forget_unusable(&db, "wallet", &wallet_scopes)
            .await
            .unwrap();
        assert_eq!(count().await, 0);

        sqlx::query("DELETE FROM accounts WHERE id = $1")
            .bind(acc)
            .execute(&db)
            .await
            .unwrap();
    }
}
