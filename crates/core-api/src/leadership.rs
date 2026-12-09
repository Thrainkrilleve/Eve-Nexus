// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Leadership tools: the member list of a unit, with compliance checks (step 5 of the coalition
//! build order; the start of Phase 3 HR).
//!
//! - `GET /api/v1/leadership/units/{id}/members`: every account whose main sits in the unit or
//!   below it, with all its characters and a list of checks (lost tokens, missing scopes,
//!   switched-off categories, alts outside the organisation, no member State, inactivity, not on
//!   Discord), plus per corporation how many of its in-game members are registered. For each
//!   category the organisation has set to *Requested*, every character's answer: granted,
//!   declined (with the date), no answer, switched off or no token.
//! - `GET /api/v1/leadership/units/{id}/members.csv`: the same as a spreadsheet. Exports leave
//!   Sovrel, so each one is written to the audit log.
//!
//! Only leaders of the unit or of a unit above it may call either; everyone else gets 404, the
//! same as for a unit that doesn't exist.

use crate::{
    AppState, account,
    admin::{AdminError, audit, db_error, not_found},
    client_ip::ClientIp,
    org,
    session::CurrentAccount,
};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::header,
    response::{IntoResponse, Response},
    routing::get,
};
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use uuid::Uuid;

/// Added to `/me` permissions for accounts that lead at least one unit, so the web app can show
/// the leadership pages. The server never trusts it: every route checks `org::can_lead`.
pub const LEAD_MARKER: &str = "org.lead";
/// Accounts listed per unit at most. A larger unit is truncated and the page says so.
const MAX_ACCOUNTS: i64 = 500;
/// A pilot whose characters have all been offline this long counts as inactive.
const INACTIVE_DAYS: i64 = 30;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/leadership/units/{id}/members", get(members))
        .route("/leadership/units/{id}/members.csv", get(members_csv))
}

pub async fn leads_anything(db: &sqlx::PgPool, account: Uuid) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM org_unit_leaders WHERE account_id = $1)")
        .bind(account)
        .fetch_one(db)
        .await
}

#[derive(Serialize, sqlx::FromRow)]
struct UnitRow {
    id: Uuid,
    kind: String,
    name: String,
    eve_id: Option<i64>,
    /// A holding corp: its page lists whoever has a character in it.
    is_holding: bool,
}

#[derive(Serialize, sqlx::FromRow)]
struct CorpRow {
    unit_id: Uuid,
    corporation_id: i64,
    name: String,
    /// From EVE's public data; `None` until the org sync has read it.
    in_game_members: Option<i32>,
    /// Characters (mains and alts) in the corp registered in Sovrel.
    registered_characters: i64,
    registered_mains: i64,
}

#[derive(sqlx::FromRow)]
struct CharRow {
    account_id: Uuid,
    character_id: i64,
    character_name: String,
    is_main: bool,
    corporation_id: i64,
    alliance_id: Option<i64>,
    token_status: Option<String>,
    restricted: Vec<String>,
    granted_scopes: Vec<String>,
    in_org: bool,
    last_login: Option<DateTime<Utc>>,
    online: Option<bool>,
    total_sp: Option<i64>,
    birthday: Option<DateTime<Utc>>,
    corp_since: Option<DateTime<Utc>>,
    ship_type_id: Option<i32>,
    solar_system_id: Option<i64>,
    home_location_id: Option<i64>,
}

#[derive(sqlx::FromRow)]
struct AccountRow {
    account_id: Uuid,
    state_name: Option<String>,
    state_is_default: Option<bool>,
    discord_linked: bool,
    discord_in_guild: Option<bool>,
    created_at: DateTime<Utc>,
    blacklisted: bool,
}

#[derive(Serialize, Clone)]
struct CharacterView {
    character_id: i64,
    character_name: String,
    is_main: bool,
    corporation_id: i64,
    alliance_id: Option<i64>,
    token_status: Option<String>,
    restricted: Vec<String>,
    in_org: bool,
    /// Each Requested category's answer for this character (see [`answer`]).
    answers: BTreeMap<&'static str, &'static str>,
    /// When the pilot declined a category for this character.
    declined_at: BTreeMap<String, DateTime<Utc>>,
    /// For the Members filters. `None` when the character doesn't share that data.
    birthday: Option<DateTime<Utc>>,
    /// When the character joined its current corporation (from its public history).
    corp_since: Option<DateTime<Utc>>,
    total_sp: Option<i64>,
    last_login: Option<DateTime<Utc>>,
    ship_type_id: Option<i32>,
    solar_system_id: Option<i64>,
    home_location_id: Option<i64>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Check {
    key: &'static str,
    /// problem: needs action; note: worth a look.
    severity: &'static str,
    text: String,
}

#[derive(Serialize)]
struct MemberView {
    account_id: Uuid,
    main: CharacterView,
    characters: Vec<CharacterView>,
    state: Option<String>,
    joined_at: DateTime<Utc>,
    last_login: Option<DateTime<Utc>>,
    online: bool,
    total_sp: i64,
    discord_linked: bool,
    checks: Vec<Check>,
    /// Each Requested category across the account's characters (see [`account_answer`]).
    answers: BTreeMap<&'static str, &'static str>,
    /// The background checks' report in brief. Not shown on the viewer's own account.
    report: Option<ReportFlags>,
}

#[derive(Serialize, sqlx::FromRow, Clone)]
struct ReportFlags {
    #[sqlx(skip)]
    blacklisted: bool,
    high: i32,
    medium: i32,
    background: i32,
    top: String,
    built_at: DateTime<Utc>,
}

#[derive(Serialize)]
struct MembersPage {
    unit: UnitRow,
    /// Categories the organisation has set to Requested, in catalogue order: one column each.
    requested: Vec<RequestedCategory>,
    corporations: Vec<CorpRow>,
    members: Vec<MemberView>,
    truncated: bool,
    discord_configured: bool,
    names: HashMap<i64, String>,
    /// Ship type names for the ship filter.
    types: HashMap<i32, crate::account::TypeView>,
}

#[derive(Serialize)]
struct RequestedCategory {
    key: &'static str,
    label: &'static str,
}

/// A character's answer to a Requested category: `granted`, `declined`, `no_answer`,
/// `switched_off` (the pilot switched it off after granting) or `no_token`.
fn answer(
    cat: &crate::scopes::Category,
    token_status: Option<&str>,
    granted_scopes: &[String],
    restricted: &[String],
    declined: bool,
) -> &'static str {
    if restricted.iter().any(|r| r == cat.key) {
        "switched_off"
    } else if !matches!(token_status, Some("valid" | "missing_scopes")) {
        "no_token"
    } else if cat
        .scopes
        .iter()
        .all(|s| granted_scopes.iter().any(|g| g == s))
    {
        "granted"
    } else if declined {
        "declined"
    } else {
        "no_answer"
    }
}

/// One answer for an account: `granted` only if every character granted; otherwise the
/// answer that most needs a leader's attention, in the order no answer, declined, switched
/// off, no token.
fn account_answer<'a>(answers: impl IntoIterator<Item = &'a str>) -> &'static str {
    const ORDER: [&str; 5] = [
        "no_answer",
        "declined",
        "switched_off",
        "no_token",
        "granted",
    ];
    let seen: BTreeSet<&str> = answers.into_iter().collect();
    ORDER
        .into_iter()
        .find(|a| seen.contains(a))
        .unwrap_or("granted")
}

/// Checks for one account. Pure, so it is unit-tested.
fn checks(
    chars: &[CharacterView],
    account: &AccountRow,
    last_login: Option<DateTime<Utc>>,
    any_online: bool,
    discord_configured: bool,
    now: DateTime<Utc>,
) -> Vec<Check> {
    let mut out = Vec::new();
    let lost: Vec<&str> = chars
        .iter()
        .filter(|c| !matches!(c.token_status.as_deref(), Some("valid" | "missing_scopes")))
        .map(|c| c.character_name.as_str())
        .collect();
    if !lost.is_empty() {
        out.push(Check {
            key: "token_lost",
            severity: "problem",
            text: format!("No working token: {}", lost.join(", ")),
        });
    }
    if account.state_name.is_none() || account.state_is_default == Some(true) {
        out.push(Check {
            key: "state",
            severity: "problem",
            text: format!(
                "Not in a member State ({})",
                account.state_name.as_deref().unwrap_or("none")
            ),
        });
    }
    let outside: Vec<&str> = chars
        .iter()
        .filter(|c| !c.in_org)
        .map(|c| c.character_name.as_str())
        .collect();
    if !outside.is_empty() {
        out.push(Check {
            key: "alts_outside",
            severity: "note",
            text: format!("Outside the organisation: {}", outside.join(", ")),
        });
    }
    let restricted: BTreeSet<&str> = chars
        .iter()
        .flat_map(|c| c.restricted.iter().map(String::as_str))
        .collect();
    if !restricted.is_empty() {
        out.push(Check {
            key: "restricted",
            severity: "note",
            text: format!(
                "Switched off: {}",
                restricted.into_iter().collect::<Vec<_>>().join(", ")
            ),
        });
    }
    if let Some(seen) = last_login
        && !any_online
        && now - seen > Duration::days(INACTIVE_DAYS)
    {
        out.push(Check {
            key: "inactive",
            severity: "note",
            text: format!("Last login {} days ago", (now - seen).num_days()),
        });
    }
    if discord_configured && (!account.discord_linked || account.discord_in_guild == Some(false)) {
        out.push(Check {
            key: "discord",
            severity: "note",
            text: if account.discord_linked {
                "Discord linked, but not on the server".into()
            } else {
                "Discord not linked".into()
            },
        });
    }
    out
}

async fn load(
    state: &AppState,
    account: &CurrentAccount,
    id: Uuid,
) -> Result<MembersPage, AdminError> {
    let db = &state.db;
    let unit: UnitRow =
        sqlx::query_as("SELECT id, kind, name, eve_id, is_holding FROM org_units WHERE id = $1")
            .bind(id)
            .fetch_optional(db)
            .await
            .map_err(db_error)?
            .ok_or_else(|| not_found("Page"))?;
    if !org::can_lead(db, account.account_id, account.is_superadmin, id)
        .await
        .map_err(db_error)?
    {
        return Err(not_found("Page"));
    }
    let holdings = org::led_holdings(db, account.account_id, account.is_superadmin)
        .await
        .map_err(db_error)?;

    let corporations: Vec<CorpRow> = sqlx::query_as(
        "WITH RECURSIVE down AS (
             SELECT id, 0 AS depth FROM org_units WHERE id = $1
             UNION
             SELECT u.id, down.depth + 1 FROM org_units u JOIN down ON u.parent_id = down.id
             WHERE down.depth < 8
               -- Holding corps only from their own corporation's page, for their leaders.
               AND (NOT u.is_holding OR (down.depth = 0 AND u.id = ANY($2)))
         )
         SELECT u.id AS unit_id, u.eve_id AS corporation_id, u.name,
                i.member_count AS in_game_members,
                (SELECT COUNT(*) FROM characters c WHERE c.corporation_id = u.eve_id) AS registered_characters,
                (SELECT COUNT(*) FROM characters c WHERE c.corporation_id = u.eve_id AND c.is_main) AS registered_mains
         FROM down JOIN org_units u ON u.id = down.id
         LEFT JOIN eve_corporation_info i ON i.corporation_id = u.eve_id
         WHERE u.kind = 'corporation'
         ORDER BY u.name",
    )
    .bind(id)
    .bind(&holdings)
    .fetch_all(db)
    .await
    .map_err(db_error)?;

    let account_ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT c.account_id FROM characters c
         WHERE c.is_main AND (
               $1 IN (SELECT a.id FROM org_ancestors(org_base_unit(c.corporation_id, c.alliance_id)) a)
               -- A holding corp has no members of its own: list whoever has a character in it.
               OR ($3 AND EXISTS (SELECT 1 FROM characters x
                                  WHERE x.account_id = c.account_id AND x.corporation_id = $4)))
         ORDER BY c.character_name
         LIMIT $2",
    )
    .bind(id)
    .bind(MAX_ACCOUNTS + 1)
    .bind(unit.is_holding)
    .bind(unit.eve_id)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let truncated = account_ids.len() as i64 > MAX_ACCOUNTS;
    let account_ids: Vec<Uuid> = account_ids
        .into_iter()
        .take(MAX_ACCOUNTS as usize)
        .collect();

    let accounts: Vec<AccountRow> = sqlx::query_as(
        "SELECT a.id AS account_id, s.name AS state_name, s.is_default AS state_is_default,
                a.discord_id IS NOT NULL AS discord_linked, a.discord_in_guild, a.created_at,
                a.blacklisted_at IS NOT NULL AS blacklisted
         FROM accounts a LEFT JOIN states s ON s.id = a.state_id
         WHERE a.id = ANY($1)",
    )
    .bind(&account_ids)
    .fetch_all(db)
    .await
    .map_err(db_error)?;

    let chars: Vec<CharRow> = sqlx::query_as(
        "SELECT c.account_id, c.character_id, c.character_name, c.is_main, c.corporation_id,
                c.alliance_id, t.status::text AS token_status,
                ARRAY(SELECT r.category FROM scope_restrictions r
                      WHERE r.character_id = c.character_id ORDER BY r.category) AS restricted,
                COALESCE(t.granted_scopes, '{}') AS granted_scopes,
                (org_base_unit(c.corporation_id, c.alliance_id) IS NOT NULL
                 -- Alts parked in a holding corp aren't outside the organisation.
                 OR EXISTS (SELECT 1 FROM org_units h
                            WHERE h.is_holding AND h.eve_id = c.corporation_id)) AS in_org,
                (loc.data->>'last_login')::timestamptz AS last_login,
                (loc.data->>'online')::boolean AS online,
                (sk.data->>'total_sp')::bigint AS total_sp,
                (pub.data->>'birthday')::timestamptz AS birthday,
                (SELECT MAX((h->>'start_date')::timestamptz)
                 FROM jsonb_array_elements(COALESCE(pub.data->'history', '[]'::jsonb)) h
                 WHERE (h->>'corporation_id')::bigint = c.corporation_id) AS corp_since,
                (loc.data->>'ship_type_id')::int AS ship_type_id,
                (loc.data->>'solar_system_id')::bigint AS solar_system_id,
                (sk.data->>'home_location_id')::bigint AS home_location_id
         FROM characters c
         LEFT JOIN esi_tokens t USING (character_id)
         LEFT JOIN character_snapshots loc
                ON loc.character_id = c.character_id AND loc.section = 'location'
         LEFT JOIN character_snapshots sk
                ON sk.character_id = c.character_id AND sk.section = 'skills'
         LEFT JOIN character_snapshots pub
                ON pub.character_id = c.character_id AND pub.section = 'public'
         WHERE c.account_id = ANY($1)
         ORDER BY c.is_main DESC, c.character_name",
    )
    .bind(&account_ids)
    .fetch_all(db)
    .await
    .map_err(db_error)?;

    let summaries: HashMap<Uuid, ReportFlags> =
        sqlx::query_as::<_, (Uuid, i32, i32, i32, String, DateTime<Utc>)>(
            "SELECT account_id, high, medium, background, top, built_at FROM reporter_summaries
         WHERE account_id = ANY($1)",
        )
        .bind(&account_ids)
        .fetch_all(db)
        .await
        .map_err(db_error)?
        .into_iter()
        .map(|(id, high, medium, background, top, built_at)| {
            (
                id,
                ReportFlags {
                    blacklisted: false,
                    high,
                    medium,
                    background,
                    top,
                    built_at,
                },
            )
        })
        .collect();

    // Requested categories and the declines behind them.
    let choice = crate::scopes::scope_choice(db).await.map_err(db_error)?;
    let requested: Vec<&'static crate::scopes::Category> = crate::scopes::CATEGORIES
        .iter()
        .filter(|c| {
            !c.required
                && crate::scopes::level_of(&choice, c.key) == crate::scopes::Level::Requested
        })
        .collect();
    let mut declines: HashMap<i64, BTreeMap<String, DateTime<Utc>>> = HashMap::new();
    for (character_id, category, at) in sqlx::query_as::<_, (i64, String, DateTime<Utc>)>(
        "SELECT a.character_id, a.category, a.answered_at FROM scope_answers a
         JOIN characters c USING (character_id)
         WHERE c.account_id = ANY($1) AND a.answer = 'declined'",
    )
    .bind(&account_ids)
    .fetch_all(db)
    .await
    .map_err(db_error)?
    {
        declines
            .entry(character_id)
            .or_default()
            .insert(category, at);
    }

    let discord_configured = state.config.discord.is_some();
    let now = Utc::now();
    let mut by_account: HashMap<Uuid, Vec<CharRow>> = HashMap::new();
    for c in chars {
        by_account.entry(c.account_id).or_default().push(c);
    }
    let accounts: HashMap<Uuid, AccountRow> =
        accounts.into_iter().map(|a| (a.account_id, a)).collect();

    // Posts for the rows, and the viewer's own post. A failure here returns no roster:
    // shipping locations and then discovering the rank query failed would be the leak.
    let viewer_post = if account.is_superadmin {
        None
    } else {
        account::best_post(db, account.account_id)
            .await
            .map_err(db_error)?
    };
    let posts = account::leadership_posts(db, &account_ids)
        .await
        .map_err(db_error)?;

    let mut ids: BTreeSet<i64> = corporations.iter().map(|c| c.corporation_id).collect();
    let mut ship_types: BTreeSet<i32> = BTreeSet::new();
    let mut members = Vec::with_capacity(account_ids.len());
    for account_id in &account_ids {
        let (Some(rows), Some(acc)) = (by_account.get(account_id), accounts.get(account_id)) else {
            continue;
        };
        let mut views: Vec<CharacterView> = rows
            .iter()
            .map(|c| {
                let declined_at = declines.get(&c.character_id).cloned().unwrap_or_default();
                let answers = requested
                    .iter()
                    .map(|cat| {
                        (
                            cat.key,
                            answer(
                                cat,
                                c.token_status.as_deref(),
                                &c.granted_scopes,
                                &c.restricted,
                                declined_at.contains_key(cat.key),
                            ),
                        )
                    })
                    .collect();
                CharacterView {
                    character_id: c.character_id,
                    character_name: c.character_name.clone(),
                    is_main: c.is_main,
                    corporation_id: c.corporation_id,
                    alliance_id: c.alliance_id,
                    token_status: c.token_status.clone(),
                    restricted: c.restricted.clone(),
                    in_org: c.in_org,
                    answers,
                    declined_at: declined_at
                        .into_iter()
                        .filter(|(k, _)| requested.iter().any(|cat| cat.key == k))
                        .collect(),
                    birthday: c.birthday,
                    corp_since: c.corp_since,
                    total_sp: c.total_sp,
                    last_login: c.last_login,
                    ship_type_id: c.ship_type_id,
                    solar_system_id: c.solar_system_id,
                    home_location_id: c.home_location_id,
                }
            })
            .collect();
        let answers = requested
            .iter()
            .map(|cat| {
                (
                    cat.key,
                    account_answer(views.iter().filter_map(|v| v.answers.get(cat.key).copied())),
                )
            })
            .collect();
        let last_login = rows.iter().filter_map(|c| c.last_login).max();
        let online_now = rows.iter().any(|c| c.online == Some(true));
        let checks = checks(&views, acc, last_login, online_now, discord_configured, now);
        // A higher post's system, ship and online flag are omitted. The viewer's own row
        // and a superadmin's view are left intact. An equal post is visible, as on reports.
        let hide = !account.is_superadmin
            && *account_id != account.account_id
            && account::strictly_outranks(viewer_post, posts.get(account_id).copied());
        let online = if hide {
            hide_live_location(&mut views);
            false
        } else {
            online_now
        };
        let Some(main) = views.iter().find(|c| c.is_main).cloned() else {
            continue;
        };
        for c in &views {
            ids.insert(c.corporation_id);
            ids.extend(c.alliance_id);
            ids.extend(c.solar_system_id);
            ids.extend(c.home_location_id);
            ship_types.extend(c.ship_type_id);
        }
        // The detection results are never shown to the pilot they're about.
        let report = (account.is_superadmin || *account_id != account.account_id)
            .then(|| match summaries.get(account_id) {
                Some(s) => Some(ReportFlags {
                    blacklisted: acc.blacklisted,
                    ..s.clone()
                }),
                None if acc.blacklisted => Some(ReportFlags {
                    blacklisted: true,
                    high: 0,
                    medium: 0,
                    background: 0,
                    top: String::new(),
                    built_at: now,
                }),
                None => None,
            })
            .flatten();
        members.push(MemberView {
            account_id: *account_id,
            main,
            state: acc.state_name.clone(),
            joined_at: acc.created_at,
            last_login,
            online,
            total_sp: rows.iter().filter_map(|c| c.total_sp).sum(),
            discord_linked: acc.discord_linked,
            checks,
            answers,
            report,
            characters: views,
        });
    }

    let names = crate::account::names_for(state, ids).await?;
    let types = crate::account::types_for(state, ship_types).await?;

    Ok(MembersPage {
        unit,
        requested: requested
            .iter()
            .map(|c| RequestedCategory {
                key: c.key,
                label: c.label,
            })
            .collect(),
        corporations,
        members,
        truncated,
        discord_configured,
        names,
        types,
    })
}

async fn members(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
) -> Result<Json<MembersPage>, AdminError> {
    let page = load(&state, &account, id).await?;
    // The list carries location, ship, home, last login, skill points and birthday for every
    // member. Opening it is a look, the same as opening one account, recorded at most once
    // per viewer and unit every 10 minutes.
    let recent: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM audit_logs
         WHERE action = 'leadership.members_viewed' AND target_id = $1
           AND actor_account_id = $2
           AND created_at > NOW() - INTERVAL '10 minutes')",
    )
    .bind(id.to_string())
    .bind(account.account_id)
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    if !recent {
        let mut tx = state.db.begin().await.map_err(db_error)?;
        audit(
            &mut tx,
            account.account_id,
            ip,
            "leadership.members_viewed",
            "org_unit",
            id,
            json!({ "unit": page.unit.name, "accounts": page.members.len() }),
        )
        .await?;
        tx.commit().await.map_err(db_error)?;
    }
    Ok(Json(page))
}

/// Drops live location from a roster row: current system, current ship, and the online flag
/// (the caller clears `MemberView.online`). Home station and last login stay; they are not
/// where the pilot is right now.
fn hide_live_location(characters: &mut [CharacterView]) {
    for c in characters {
        c.ship_type_id = None;
        c.solar_system_id = None;
    }
}

/// Quotes a CSV field, and defuses spreadsheet formulas (`=`, `+`, `-`, `@` at the start).
fn csv_field(s: &str) -> String {
    let s = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{s}")
    } else {
        s.to_string()
    };
    format!("\"{}\"", s.replace('"', "\"\""))
}

async fn members_csv(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
) -> Result<Response, AdminError> {
    let page = load(&state, &account, id).await?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "leadership.members_exported",
        "org_unit",
        id,
        json!({ "unit": page.unit.name, "accounts": page.members.len() }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;

    let name = |id: Option<i64>| {
        id.and_then(|i| page.names.get(&i).cloned())
            .unwrap_or_default()
    };
    let mut out = String::from(
        "main,main_id,corporation,alliance,characters,state,joined,last_login,total_sp,discord,problems,notes",
    );
    for r in &page.requested {
        out.push(',');
        out.push_str(&csv_field(r.label));
    }
    out.push('\n');
    for m in &page.members {
        let (problems, notes): (Vec<&Check>, Vec<&Check>) =
            m.checks.iter().partition(|c| c.severity == "problem");
        let join = |v: Vec<&Check>| {
            v.iter()
                .map(|c| c.text.as_str())
                .collect::<Vec<_>>()
                .join("; ")
        };
        let mut row = vec![
            csv_field(&m.main.character_name),
            m.main.character_id.to_string(),
            csv_field(&name(Some(m.main.corporation_id))),
            csv_field(&name(m.main.alliance_id)),
            csv_field(
                &m.characters
                    .iter()
                    .map(|c| c.character_name.as_str())
                    .collect::<Vec<_>>()
                    .join("; "),
            ),
            csv_field(m.state.as_deref().unwrap_or("")),
            m.joined_at.format("%Y-%m-%d").to_string(),
            m.last_login
                .map(|d| d.format("%Y-%m-%d").to_string())
                .unwrap_or_default(),
            m.total_sp.to_string(),
            if m.discord_linked { "yes" } else { "no" }.to_string(),
            csv_field(&join(problems)),
            csv_field(&join(notes)),
        ];
        row.extend(page.requested.iter().map(|r| {
            csv_field(
                &m.answers
                    .get(r.key)
                    .copied()
                    .unwrap_or("")
                    .replace('_', " "),
            )
        }));
        out.push_str(&row.join(","));
        out.push('\n');
    }
    let file = format!(
        "attachment; filename=\"members-{}.csv\"",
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

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(name: &str, status: Option<&str>, in_org: bool, restricted: &[&str]) -> CharacterView {
        CharacterView {
            character_id: 1,
            character_name: name.into(),
            is_main: false,
            corporation_id: 1,
            alliance_id: None,
            token_status: status.map(Into::into),
            restricted: restricted.iter().map(|s| s.to_string()).collect(),
            in_org,
            answers: BTreeMap::new(),
            declined_at: BTreeMap::new(),
            birthday: None,
            corp_since: None,
            total_sp: None,
            last_login: None,
            ship_type_id: None,
            solar_system_id: None,
            home_location_id: None,
        }
    }
    fn acc(state: Option<&str>, default: bool, discord: bool) -> AccountRow {
        AccountRow {
            account_id: Uuid::nil(),
            state_name: state.map(Into::into),
            state_is_default: state.map(|_| default),
            discord_linked: discord,
            discord_in_guild: discord.then_some(true),
            created_at: Utc::now(),
            blacklisted: false,
        }
    }
    fn keys(c: &[Check]) -> Vec<&'static str> {
        c.iter().map(|c| c.key).collect()
    }

    #[test]
    fn requested_category_answers() {
        let cat = crate::scopes::category("wallet").expect("wallet category");
        let all: Vec<String> = cat.scopes.iter().map(|s| s.to_string()).collect();
        let none: Vec<String> = vec![];
        let off = vec!["wallet".to_string()];
        assert_eq!(answer(cat, Some("valid"), &all, &none, false), "granted");
        assert_eq!(answer(cat, Some("valid"), &none, &none, false), "no_answer");
        assert_eq!(answer(cat, Some("valid"), &none, &none, true), "declined");
        // A grant after a decline counts as granted.
        assert_eq!(
            answer(cat, Some("missing_scopes"), &all, &none, true),
            "granted"
        );
        assert_eq!(
            answer(cat, Some("valid"), &all, &off, false),
            "switched_off"
        );
        assert_eq!(answer(cat, Some("revoked"), &all, &none, false), "no_token");
        assert_eq!(answer(cat, None, &none, &none, false), "no_token");
    }

    #[test]
    fn an_account_answer_shows_what_needs_attention() {
        assert_eq!(account_answer(["granted", "granted"]), "granted");
        assert_eq!(account_answer(["granted", "declined"]), "declined");
        assert_eq!(account_answer(["declined", "no_answer"]), "no_answer");
        assert_eq!(account_answer(["switched_off", "no_token"]), "switched_off");
        assert_eq!(account_answer([]), "granted");
    }

    #[test]
    fn a_healthy_member_has_no_checks() {
        let now = Utc::now();
        let c = checks(
            &[ch("Main", Some("valid"), true, &[])],
            &acc(Some("Member"), false, true),
            Some(now - Duration::days(2)),
            false,
            true,
            now,
        );
        assert!(c.is_empty(), "{c:?}");
    }

    #[test]
    fn problems_and_notes_are_found() {
        let now = Utc::now();
        let c = checks(
            &[
                ch("Main", Some("valid"), true, &["wallet"]),
                ch("Spy", Some("revoked"), false, &["mail", "wallet"]),
                ch("Alt", Some("valid"), true, &[]),
                ch("New", None, true, &[]),
            ],
            &acc(Some("Guest"), true, false),
            Some(now - Duration::days(45)),
            false,
            true,
            now,
        );
        assert_eq!(
            keys(&c),
            [
                "token_lost",
                "state",
                "alts_outside",
                "restricted",
                "inactive",
                "discord"
            ]
        );
        assert_eq!(c[0].text, "No working token: Spy, New");
        assert_eq!(c[3].text, "Switched off: mail, wallet");
        // Online now, or Discord not set up: no inactivity / Discord notes.
        let c = checks(
            &[ch("Main", Some("valid"), true, &[])],
            &acc(Some("Member"), false, false),
            Some(now - Duration::days(45)),
            true,
            false,
            now,
        );
        assert!(c.is_empty(), "{c:?}");
    }

    #[test]
    fn higher_posts_lose_system_and_ship() {
        let mut row = vec![ch("Ceo", Some("valid"), true, &[])];
        row[0].ship_type_id = Some(670);
        row[0].solar_system_id = Some(30_000_142);
        row[0].home_location_id = Some(60_003_760);
        hide_live_location(&mut row);
        assert_eq!(row[0].ship_type_id, None);
        assert_eq!(row[0].solar_system_id, None);
        assert_eq!(row[0].home_location_id, Some(60_003_760));
    }

    #[test]
    fn csv_fields_are_quoted_and_formulas_defused() {
        assert_eq!(csv_field("a \"b\""), "\"a \"\"b\"\"\"");
        assert_eq!(csv_field("=HYPERLINK(1)"), "\"'=HYPERLINK(1)\"");
        assert_eq!(csv_field("-5"), "\"'-5\"");
    }
}
