// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Alliance Auth import (docs/design/aa-import.md), slice 1: accounts, characters, States,
//! groups, memberships, requests and Discord links from an `aa-sovrel-export` file.
//!
//! Superadmins only. Upload checks the file and keeps it; the preview is computed against the
//! database as it is now and writes nothing; apply runs in one transaction and records what
//! each AA row became (`import_links`), so a later export adds what is new.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Read;

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    AppState,
    admin::{AdminError, Tx, audit, bad, conflict, db_error, not_found},
    client_ip::ClientIp,
    session::{self, CurrentAccount},
};

const SOURCE: &str = "allianceauth";
const FORMAT: &str = "sovrel-aa-export";
const VERSION: u32 = 1;
/// Upload limit (gzip). A 10,000-pilot install exports to a few MB.
const MAX_UPLOAD: usize = 64 * 1024 * 1024;
/// Limit after decompressing, so a small file can't expand without bound.
const MAX_BODY: u64 = 512 * 1024 * 1024;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/admin/imports",
            get(list)
                .post(upload)
                .layer(DefaultBodyLimit::max(MAX_UPLOAD)),
        )
        .route("/admin/imports/{id}", get(preview))
        .route("/admin/imports/{id}/apply", post(apply))
        .route("/admin/imports/{id}/discard", post(discard))
}

// ---------------------------------------------------------------------------
// The file
// ---------------------------------------------------------------------------

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Header {
    pub format: String,
    pub version: u32,
    #[serde(default)]
    pub exported_at: Option<String>,
    #[serde(default)]
    pub allianceauth: Option<String>,
    #[serde(default)]
    pub exported: Vec<String>,
    #[serde(default)]
    pub skipped: Vec<String>,
    #[serde(default)]
    pub counts: BTreeMap<String, u64>,
    pub body_sha256: String,
}

#[derive(Deserialize, Default, Debug)]
pub struct Body {
    #[serde(default)]
    pub users: Vec<AaUser>,
    #[serde(default)]
    pub characters: Vec<AaCharacter>,
    #[serde(default)]
    pub states: Vec<AaState>,
    #[serde(default)]
    pub groups: Vec<AaGroup>,
    #[serde(default)]
    pub group_memberships: Vec<AaMembership>,
    #[serde(default)]
    pub group_requests: Vec<AaRequest>,
    #[serde(default)]
    pub permissions: BTreeMap<String, String>,
    #[serde(default)]
    pub discord: Vec<AaDiscord>,
    #[serde(default)]
    pub smart_groups: Vec<AaSmartGroup>,
    #[serde(default)]
    pub smart_filters: Vec<AaSmartFilter>,
    /// Names of the EVE IDs the smart filters point at, by ID.
    #[serde(default)]
    pub smart_filter_names: BTreeMap<String, AaName>,
}

#[derive(Deserialize, Debug)]
pub struct AaSmartGroup {
    pub group_id: i64,
    #[serde(default)]
    pub auto_group: bool,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub can_grace: bool,
    #[serde(default)]
    pub filters: Vec<i64>,
}

#[derive(Deserialize, Debug)]
pub struct AaSmartFilter {
    pub id: i64,
    pub app: String,
    pub model: String,
    #[serde(default)]
    pub grace_period: i64,
    /// None when AA's filter row is gone.
    pub fields: Option<serde_json::Map<String, Value>>,
}

#[derive(Deserialize, Debug)]
pub struct AaName {
    pub category: String,
    pub name: Option<String>,
}

#[derive(Deserialize, Debug)]
pub struct AaUser {
    pub id: i64,
    #[serde(default = "yes")]
    pub is_active: bool,
    #[serde(default)]
    pub main_character_id: Option<i64>,
}

#[derive(Deserialize, Debug)]
pub struct AaCharacter {
    pub character_id: i64,
    pub name: String,
    pub corporation_id: i64,
    #[serde(default)]
    pub corporation_name: Option<String>,
    #[serde(default)]
    pub alliance_id: Option<i64>,
    #[serde(default)]
    pub alliance_name: Option<String>,
    #[serde(default)]
    pub faction_id: Option<i64>,
    pub owner_hash: String,
    pub user_id: i64,
}

#[derive(Deserialize, Debug)]
pub struct AaState {
    pub id: i64,
    pub name: String,
    pub priority: i32,
    #[serde(default)]
    pub default: bool,
    #[serde(default)]
    pub characters: Vec<i64>,
    #[serde(default)]
    pub corporations: Vec<i64>,
    #[serde(default)]
    pub alliances: Vec<i64>,
    #[serde(default)]
    pub factions: Vec<i64>,
    #[serde(default)]
    pub permissions: Vec<String>,
}

#[derive(Deserialize, Debug)]
pub struct AaGroup {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub internal: bool,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub open: bool,
    #[serde(default)]
    pub states: Vec<String>,
    #[serde(default)]
    pub leaders: Vec<i64>,
    #[serde(default)]
    pub permissions: Vec<String>,
}

#[derive(Deserialize, Debug)]
pub struct AaMembership {
    pub user_id: i64,
    pub group_id: i64,
}

#[derive(Deserialize, Debug)]
pub struct AaRequest {
    pub user_id: i64,
    pub group_id: i64,
    #[serde(default)]
    pub leave: bool,
}

#[derive(Deserialize, Debug)]
pub struct AaDiscord {
    pub user_id: i64,
    pub uid: i64,
}

fn yes() -> bool {
    true
}

/// Checks and splits an export file: gzip, one header line, then the body whose SHA-256 the
/// header names.
pub fn parse(file: &[u8]) -> Result<(Header, Body), String> {
    let mut raw = Vec::new();
    flate2::read::GzDecoder::new(file)
        .take(MAX_BODY + 1)
        .read_to_end(&mut raw)
        .map_err(|_| "This isn't an export file (not gzip).".to_string())?;
    if raw.len() as u64 > MAX_BODY {
        return Err("The export is too large.".into());
    }
    let split = raw
        .iter()
        .position(|&b| b == b'\n')
        .ok_or("The export has no header line.")?;
    let header: Header = serde_json::from_slice(&raw[..split])
        .map_err(|e| format!("The export's header can't be read: {e}"))?;
    if header.format != FORMAT {
        return Err("This isn't an Alliance Auth export for Sovrel.".into());
    }
    if header.version != VERSION {
        return Err(format!(
            "Export format version {} isn't supported (this Sovrel reads version {VERSION}). Update the exporter or Sovrel.",
            header.version
        ));
    }
    let body = &raw[split + 1..];
    if hex::encode(Sha256::digest(body)) != header.body_sha256.to_ascii_lowercase() {
        return Err("The export is damaged (checksum mismatch). Export it again.".into());
    }
    let body: Body = serde_json::from_slice(body)
        .map_err(|e| format!("The export's data can't be read: {e}"))?;
    Ok((header, body))
}

// ---------------------------------------------------------------------------
// Mapping rules (pure, unit-tested)
// ---------------------------------------------------------------------------

/// Sovrel group kind for an AA group.
pub fn group_kind(g: &AaGroup) -> &'static str {
    if g.internal || g.hidden {
        "hidden"
    } else if g.open {
        "open"
    } else {
        "requestable"
    }
}

/// A slug Sovrel accepts (1-40 lowercase letters, digits or dashes).
pub fn slugify(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out: String = out.trim_matches('-').chars().take(40).collect();
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() {
        "imported".into()
    } else {
        out
    }
}

/// The Sovrel permissions suggested for an AA permission. The admin confirms each one.
pub fn suggest(aa: &str) -> &'static [&'static str] {
    match aa {
        "auth.group_management" | "groupmanagement.group_management" => &["groups.members.manage"],
        "auth.human_resources"
        | "corptools.global_hr"
        | "corptools.alliance_hr"
        | "corptools.state_hr"
        | "audit.global_hr"
        | "audit.alliance_hr"
        | "aa_bb.full_access" => &["hr.audit.view"],
        "aa_bb.recruiter_access" | "corptools.corp_hr" | "audit.corp_hr" => {
            &["hr.applications.act"]
        }
        "aa_bb.can_blacklist_characters" => &["blacklist.manage"],
        "aa_reporter.manage_config" => &["reporter.manage"],
        "aasrp.manage_srp" | "aasrp.manage_srp_requests" | "srp.srp_management" => {
            &["ops.srp.approve"]
        }
        "afat.manage_afat" | "fleetactivitytracking.fleetactivitytracking" => {
            &["ops.fleets.manage"]
        }
        "buybackprogram.manage_programs" | "buybackprogram.manage_all_programs" => {
            &["ops.buyback.manage"]
        }
        "fittings.manage" => &["ops.doctrines.manage"],
        "timerboard.timer_management" | "structures.add_structure_owner" => &["ops.timers.manage"],
        "hrapplications.human_resources" => &["hr.applications.act"],
        _ => &[],
    }
}

/// Model permissions (Django's add/change/delete/view) carry nothing Sovrel can use.
fn is_model_permission(code: &str) -> bool {
    code.split_once('.')
        .map(|(_, c)| {
            ["add_", "change_", "delete_", "view_"]
                .iter()
                .any(|p| c.starts_with(p))
        })
        .unwrap_or(true)
}

// ---------------------------------------------------------------------------
// Plan: what applying would do, computed against the database as it is now
// ---------------------------------------------------------------------------

#[derive(Serialize, Default, Debug)]
pub struct Plan {
    pub accounts_new: usize,
    pub accounts_existing: usize,
    pub users_without_characters: usize,
    pub characters_new: usize,
    pub characters_existing: usize,
    pub character_conflicts: Vec<CharacterConflict>,
    pub states: Vec<StatePlan>,
    pub states_removed: Vec<RemovedState>,
    pub groups: Vec<GroupPlan>,
    pub memberships: usize,
    pub requests: usize,
    pub discord_links: usize,
    pub discord_conflicts: usize,
    pub permissions: Vec<PermissionPlan>,
}

#[derive(Serialize, Debug)]
pub struct CharacterConflict {
    pub character_id: i64,
    pub name: String,
    pub reason: &'static str,
}

#[derive(Serialize, Debug)]
pub struct StatePlan {
    pub name: String,
    pub priority: i32,
    pub default: bool,
    /// Updates the Sovrel State with the same name, or creates one.
    pub existing: bool,
    pub rules: usize,
    /// AA lists these characters by name; Sovrel has no per-character rule.
    pub characters_not_ruled: usize,
}

#[derive(Serialize, Debug)]
pub struct RemovedState {
    pub name: String,
    pub accounts: i64,
    /// OIDC app access rules on this State, removed with it.
    pub app_rules: i64,
    pub permissions: Vec<String>,
}

#[derive(Serialize, Debug)]
pub struct GroupPlan {
    pub name: String,
    pub kind: &'static str,
    pub existing: bool,
    pub members: usize,
    /// The smart group's rules in plain words, if it has any Sovrel can follow.
    pub rules: Option<String>,
    /// AA filters Sovrel has no rule for (left out).
    pub rules_skipped: Vec<String>,
}

#[derive(Serialize, Debug)]
pub struct PermissionPlan {
    pub aa: String,
    pub description: String,
    pub used_by: Vec<String>,
    pub suggested: Vec<&'static str>,
}

/// Characters by AA user, and each user's chosen main.
struct Owned<'a> {
    by_user: BTreeMap<i64, Vec<&'a AaCharacter>>,
}

fn owned(body: &Body) -> Owned<'_> {
    let mut by_user: BTreeMap<i64, Vec<&AaCharacter>> = BTreeMap::new();
    for c in &body.characters {
        by_user.entry(c.user_id).or_default().push(c);
    }
    Owned { by_user }
}

async fn existing_characters(
    tx: &mut Tx<'_>,
    ids: &[i64],
) -> Result<HashMap<i64, (Uuid, String)>, AdminError> {
    let rows: Vec<(i64, Uuid, String)> = sqlx::query_as(
        "SELECT character_id, account_id, owner_hash FROM characters WHERE character_id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db_error)?;
    Ok(rows.into_iter().map(|(c, a, h)| (c, (a, h))).collect())
}

async fn linked(tx: &mut Tx<'_>, kind: &str) -> Result<HashMap<i64, Uuid>, AdminError> {
    let rows: Vec<(i64, Uuid)> = sqlx::query_as(
        "SELECT source_id, target_id FROM import_links WHERE source = $1 AND kind = $2",
    )
    .bind(SOURCE)
    .bind(kind)
    .fetch_all(&mut **tx)
    .await
    .map_err(db_error)?;
    Ok(rows.into_iter().collect())
}

/// The Sovrel account an AA user lands in: one that already holds one of its characters with
/// the same owner hash, an earlier import's, or none (a new account).
fn account_for(
    chars: &[&AaCharacter],
    existing: &HashMap<i64, (Uuid, String)>,
    links: &HashMap<i64, Uuid>,
    user: i64,
) -> Option<Uuid> {
    chars
        .iter()
        .find_map(|c| {
            existing
                .get(&c.character_id)
                .filter(|(_, h)| *h == c.owner_hash)
                .map(|(a, _)| *a)
        })
        .or_else(|| links.get(&user).copied())
}

async fn plan(tx: &mut Tx<'_>, body: &Body) -> Result<Plan, AdminError> {
    let mut p = Plan::default();
    let owned = owned(body);
    let ids: Vec<i64> = body.characters.iter().map(|c| c.character_id).collect();
    let existing = existing_characters(tx, &ids).await?;
    let user_links = linked(tx, "user").await?;

    for u in &body.users {
        let Some(chars) = owned.by_user.get(&u.id) else {
            p.users_without_characters += 1;
            continue;
        };
        let account = account_for(chars, &existing, &user_links, u.id);
        if account.is_some() {
            p.accounts_existing += 1;
        } else {
            p.accounts_new += 1;
        }
        for c in chars {
            match existing.get(&c.character_id) {
                None => p.characters_new += 1,
                Some((a, h)) if *h == c.owner_hash && Some(*a) == account => {
                    p.characters_existing += 1
                }
                Some((_, h)) if *h == c.owner_hash => {
                    p.character_conflicts.push(CharacterConflict {
                        character_id: c.character_id,
                        name: c.name.clone(),
                        reason: "Already on another Sovrel account",
                    })
                }
                Some(_) => p.character_conflicts.push(CharacterConflict {
                    character_id: c.character_id,
                    name: c.name.clone(),
                    reason: "Owned by someone else now (different owner hash)",
                }),
            }
        }
    }

    // States replace Sovrel's: same name updates in place, the rest go.
    if !body.states.is_empty() {
        let names: HashSet<String> = body.states.iter().map(|s| s.name.to_lowercase()).collect();
        let sovrel: Vec<(Uuid, String, i64, i64, Vec<String>)> = sqlx::query_as(
            "SELECT s.id, s.name,
                    (SELECT COUNT(*) FROM accounts a WHERE a.state_id = s.id),
                    (SELECT COUNT(*) FROM oidc_client_rules r WHERE r.state_id = s.id),
                    COALESCE(ARRAY(SELECT permission_code FROM state_permissions sp
                                   WHERE sp.state_id = s.id ORDER BY 1), '{}')
             FROM states s ORDER BY s.priority DESC",
        )
        .fetch_all(&mut **tx)
        .await
        .map_err(db_error)?;
        let kept: HashSet<String> = sovrel
            .iter()
            .filter(|s| names.contains(&s.1.to_lowercase()))
            .map(|s| s.1.to_lowercase())
            .collect();
        for s in &body.states {
            p.states.push(StatePlan {
                name: s.name.clone(),
                priority: s.priority,
                default: s.default,
                existing: kept.contains(&s.name.to_lowercase()),
                rules: s.corporations.len() + s.alliances.len() + s.factions.len(),
                characters_not_ruled: s.characters.len(),
            });
        }
        for (_, name, accounts, app_rules, permissions) in sovrel {
            if !names.contains(&name.to_lowercase()) {
                p.states_removed.push(RemovedState {
                    name,
                    accounts,
                    app_rules,
                    permissions,
                });
            }
        }
    }

    let group_links = linked(tx, "group").await?;
    let sovrel_groups: Vec<(Uuid, String, String)> =
        sqlx::query_as("SELECT id, name, slug FROM groups")
            .fetch_all(&mut **tx)
            .await
            .map_err(db_error)?;
    // AA group IDs stand in for the Sovrel groups the preview hasn't made yet.
    let stand_in = |aa: i64| Some(Uuid::from_u128(aa as u128));
    let names = smart_names(body, |aa| Uuid::from_u128(aa as u128));
    for g in &body.groups {
        let existing = group_links.contains_key(&g.id)
            || sovrel_groups
                .iter()
                .any(|(_, n, s)| n.eq_ignore_ascii_case(&g.name) || *s == slugify(&g.name));
        let smart = body.smart_groups.iter().find(|s| s.group_id == g.id);
        let (rule, rules_skipped) = match smart {
            Some(s) => smart_rule(s, &body.smart_filters, &stand_in),
            None => (None, vec![]),
        };
        let kind = if rule.is_some() && smart.is_some_and(|s| s.auto_group) {
            "auto"
        } else {
            group_kind(g)
        };
        p.groups.push(GroupPlan {
            name: g.name.clone(),
            kind,
            rules: rule.as_ref().map(|r| r.describe(&names)),
            rules_skipped,
            existing,
            members: body
                .group_memberships
                .iter()
                .filter(|m| m.group_id == g.id && owned.by_user.contains_key(&m.user_id))
                .count(),
        });
    }
    p.memberships = body
        .group_memberships
        .iter()
        .filter(|m| owned.by_user.contains_key(&m.user_id))
        .count();
    p.requests = body
        .group_requests
        .iter()
        .filter(|r| !r.leave && owned.by_user.contains_key(&r.user_id))
        .count();

    let uids: Vec<i64> = body.discord.iter().map(|d| d.uid).collect();
    let taken: Vec<(i64, Uuid)> =
        sqlx::query_as("SELECT discord_id, id FROM accounts WHERE discord_id = ANY($1)")
            .bind(&uids)
            .fetch_all(&mut **tx)
            .await
            .map_err(db_error)?;
    for d in &body.discord {
        if !owned.by_user.contains_key(&d.user_id) {
            continue;
        }
        let chars = &owned.by_user[&d.user_id];
        let account = account_for(chars, &existing, &user_links, d.user_id);
        match taken.iter().find(|(u, _)| *u == d.uid) {
            Some((_, a)) if Some(*a) != account => p.discord_conflicts += 1,
            _ => p.discord_links += 1,
        }
    }

    // Permissions that mean something outside Django's model admin, with who has them.
    let mut used: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for s in &body.states {
        for code in &s.permissions {
            used.entry(code)
                .or_default()
                .insert(format!("State {}", s.name));
        }
    }
    for g in &body.groups {
        for code in &g.permissions {
            used.entry(code)
                .or_default()
                .insert(format!("Group {}", g.name));
        }
    }
    for (code, by) in used {
        if is_model_permission(code) {
            continue;
        }
        p.permissions.push(PermissionPlan {
            aa: code.to_string(),
            description: body.permissions.get(code).cloned().unwrap_or_default(),
            used_by: by.into_iter().collect(),
            suggested: suggest(code).to_vec(),
        });
    }
    Ok(p)
}

// ---------------------------------------------------------------------------
// Apply
// ---------------------------------------------------------------------------

#[derive(Serialize, Default, Debug)]
pub struct Report {
    pub accounts_created: usize,
    pub accounts_reused: usize,
    pub characters_added: usize,
    pub characters_skipped: usize,
    pub states_created: usize,
    pub states_updated: usize,
    pub states_removed: usize,
    pub groups_created: usize,
    pub groups_reused: usize,
    pub memberships_added: usize,
    pub requests_added: usize,
    pub discord_linked: usize,
    pub permissions_granted: usize,
    pub group_rules_imported: usize,
}

async fn link(
    tx: &mut Tx<'_>,
    kind: &str,
    source_id: i64,
    target: Uuid,
    import: Uuid,
) -> Result<(), AdminError> {
    sqlx::query(
        "INSERT INTO import_links (source, kind, source_id, target_id, import_id)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (source, kind, source_id) DO UPDATE SET target_id = $4, import_id = $5",
    )
    .bind(SOURCE)
    .bind(kind)
    .bind(source_id)
    .bind(target)
    .bind(import)
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    Ok(())
}

/// Grants the Sovrel permissions the admin mapped from the AA ones, skipping unknown codes.
fn mapped(
    aa: &[String],
    map: &BTreeMap<String, Vec<String>>,
    known: &HashSet<String>,
) -> BTreeSet<String> {
    aa.iter()
        .filter_map(|c| map.get(c))
        .flatten()
        .filter(|c| known.contains(*c))
        .cloned()
        .collect()
}

async fn run(
    tx: &mut Tx<'_>,
    body: &Body,
    import: Uuid,
    permission_map: &BTreeMap<String, Vec<String>>,
) -> Result<Report, AdminError> {
    let mut r = Report::default();
    let known: HashSet<String> = sqlx::query_scalar("SELECT code FROM permissions")
        .fetch_all(&mut **tx)
        .await
        .map_err(db_error)?
        .into_iter()
        .collect();
    let owned = owned(body);

    // --- States: same name updates in place, every other Sovrel State goes.
    let mut state_ids: HashMap<String, Uuid> = HashMap::new();
    if !body.states.is_empty() {
        let names: Vec<String> = body.states.iter().map(|s| s.name.to_lowercase()).collect();
        let removed = sqlx::query("DELETE FROM states WHERE NOT (lower(name) = ANY($1))")
            .bind(&names)
            .execute(&mut **tx)
            .await
            .map_err(db_error)?;
        r.states_removed = removed.rows_affected() as usize;
        // Priorities and the default are unique: clear them before setting AA's.
        sqlx::query(
            "UPDATE states SET is_default = FALSE,
                    priority = -1000000 - (SELECT COUNT(*) FROM states s2 WHERE s2.id < states.id)",
        )
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
        for s in &body.states {
            let existing: Option<Uuid> =
                sqlx::query_scalar("SELECT id FROM states WHERE lower(name) = lower($1)")
                    .bind(&s.name)
                    .fetch_optional(&mut **tx)
                    .await
                    .map_err(db_error)?;
            let id = match existing {
                Some(id) => {
                    sqlx::query(
                        "UPDATE states SET name = $2, priority = $3, is_default = $4, updated_at = NOW()
                         WHERE id = $1",
                    )
                    .bind(id)
                    .bind(&s.name)
                    .bind(s.priority)
                    .bind(s.default)
                    .execute(&mut **tx)
                    .await
                    .map_err(db_error)?;
                    r.states_updated += 1;
                    id
                }
                None => {
                    let slug = free_slug(tx, "states", &slugify(&s.name)).await?;
                    let id: Uuid = sqlx::query_scalar(
                        "INSERT INTO states (slug, name, priority, is_default) VALUES ($1, $2, $3, $4)
                         RETURNING id",
                    )
                    .bind(slug)
                    .bind(&s.name)
                    .bind(s.priority)
                    .bind(s.default)
                    .fetch_one(&mut **tx)
                    .await
                    .map_err(db_error)?;
                    r.states_created += 1;
                    id
                }
            };
            sqlx::query("DELETE FROM state_rules WHERE state_id = $1")
                .bind(id)
                .execute(&mut **tx)
                .await
                .map_err(db_error)?;
            for (kind, list) in [
                ("corporation", &s.corporations),
                ("alliance", &s.alliances),
                ("faction", &s.factions),
            ] {
                sqlx::query(
                    "INSERT INTO state_rules (state_id, entity_type, entity_id)
                     SELECT $1, $2::state_rule_entity_type, unnest($3::BIGINT[])",
                )
                .bind(id)
                .bind(kind)
                .bind(list)
                .execute(&mut **tx)
                .await
                .map_err(db_error)?;
            }
            sqlx::query("DELETE FROM state_permissions WHERE state_id = $1")
                .bind(id)
                .execute(&mut **tx)
                .await
                .map_err(db_error)?;
            for code in mapped(&s.permissions, permission_map, &known) {
                sqlx::query(
                    "INSERT INTO state_permissions (state_id, permission_code) VALUES ($1, $2)",
                )
                .bind(id)
                .bind(&code)
                .execute(&mut **tx)
                .await
                .map_err(db_error)?;
                r.permissions_granted += 1;
            }
            link(tx, "state", s.id, id, import).await?;
            state_ids.insert(s.name.to_lowercase(), id);
        }
    }

    // --- Accounts and characters.
    let ids: Vec<i64> = body.characters.iter().map(|c| c.character_id).collect();
    let existing = existing_characters(tx, &ids).await?;
    let user_links = linked(tx, "user").await?;
    let mut accounts: HashMap<i64, Uuid> = HashMap::new();
    for u in &body.users {
        let Some(chars) = owned.by_user.get(&u.id) else {
            continue;
        };
        let account = match account_for(chars, &existing, &user_links, u.id) {
            Some(a) => {
                r.accounts_reused += 1;
                a
            }
            None => {
                r.accounts_created += 1;
                sqlx::query_scalar("INSERT INTO accounts (is_active) VALUES ($1) RETURNING id")
                    .bind(u.is_active)
                    .fetch_one(&mut **tx)
                    .await
                    .map_err(db_error)?
            }
        };
        link(tx, "user", u.id, account, import).await?;
        accounts.insert(u.id, account);
        let has_main: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM characters WHERE account_id = $1 AND is_main)",
        )
        .bind(account)
        .fetch_one(&mut **tx)
        .await
        .map_err(db_error)?;
        let main = u
            .main_character_id
            .filter(|m| chars.iter().any(|c| c.character_id == *m))
            .unwrap_or(chars[0].character_id);
        for c in chars {
            match existing.get(&c.character_id) {
                Some((a, h)) if *h == c.owner_hash && *a == account => continue,
                Some(_) => {
                    r.characters_skipped += 1;
                    continue;
                }
                None => {}
            }
            sqlx::query(
                "INSERT INTO characters (character_id, account_id, character_name, owner_hash, is_main,
                                         corporation_id, alliance_id, faction_id)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(c.character_id)
            .bind(account)
            .bind(&c.name)
            .bind(&c.owner_hash)
            .bind(!has_main && c.character_id == main)
            .bind(c.corporation_id)
            .bind(c.alliance_id)
            .bind(c.faction_id)
            .execute(&mut **tx)
            .await
            .map_err(db_error)?;
            r.characters_added += 1;
        }
    }
    // Names for corporations and alliances, so lists read before ESI catches up.
    for c in &body.characters {
        for (id, category, name) in [
            (
                Some(c.corporation_id),
                "corporation",
                c.corporation_name.as_deref(),
            ),
            (c.alliance_id, "alliance", c.alliance_name.as_deref()),
        ] {
            if let (Some(id), Some(name)) = (id, name.filter(|n| !n.is_empty())) {
                sqlx::query(
                    "INSERT INTO eve_entity_names (id, category, name) VALUES ($1, $2, $3)
                     ON CONFLICT (id) DO NOTHING",
                )
                .bind(id)
                .bind(category)
                .bind(name)
                .execute(&mut **tx)
                .await
                .map_err(db_error)?;
            }
        }
    }

    // --- Discord links, where neither side is taken.
    for d in &body.discord {
        let Some(account) = accounts.get(&d.user_id) else {
            continue;
        };
        let done = sqlx::query(
            "UPDATE accounts SET discord_id = $2, updated_at = NOW()
             WHERE id = $1 AND discord_id IS NULL
               AND NOT EXISTS (SELECT 1 FROM accounts WHERE discord_id = $2)",
        )
        .bind(account)
        .bind(d.uid)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
        r.discord_linked += done.rows_affected() as usize;
    }

    // --- Groups, their States, permissions and members.
    let group_links = linked(tx, "group").await?;
    let mut group_ids: HashMap<i64, Uuid> = HashMap::new();
    for g in &body.groups {
        let found: Option<Uuid> = match group_links.get(&g.id) {
            Some(id) => sqlx::query_scalar("SELECT id FROM groups WHERE id = $1")
                .bind(id)
                .fetch_optional(&mut **tx)
                .await
                .map_err(db_error)?,
            None => sqlx::query_scalar(
                "SELECT id FROM groups WHERE lower(name) = lower($1) OR slug = $2 LIMIT 1",
            )
            .bind(&g.name)
            .bind(slugify(&g.name))
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_error)?,
        };
        let id = match found {
            Some(id) => {
                r.groups_reused += 1;
                id
            }
            None => {
                let slug = free_slug(tx, "groups", &slugify(&g.name)).await?;
                r.groups_created += 1;
                sqlx::query_scalar(
                    "INSERT INTO groups (slug, name, description, kind)
                     VALUES ($1, $2, $3, $4::group_kind) RETURNING id",
                )
                .bind(slug)
                .bind(&g.name)
                .bind(&g.description)
                .bind(group_kind(g))
                .fetch_one(&mut **tx)
                .await
                .map_err(db_error)?
            }
        };
        link(tx, "group", g.id, id, import).await?;
        group_ids.insert(g.id, id);
        // In AA a group without States is open to every State.
        let all_states: Vec<String> = state_ids.keys().cloned().collect();
        let states = if g.states.is_empty() {
            &all_states
        } else {
            &g.states
        };
        for state in states {
            if let Some(s) = state_ids.get(&state.to_lowercase()) {
                sqlx::query(
                    "INSERT INTO group_eligible_states (group_id, state_id) VALUES ($1, $2)
                     ON CONFLICT DO NOTHING",
                )
                .bind(id)
                .bind(s)
                .execute(&mut **tx)
                .await
                .map_err(db_error)?;
            }
        }
        for code in mapped(&g.permissions, permission_map, &known) {
            let done = sqlx::query(
                "INSERT INTO group_permissions (group_id, permission_code) VALUES ($1, $2)
                 ON CONFLICT DO NOTHING",
            )
            .bind(id)
            .bind(&code)
            .execute(&mut **tx)
            .await
            .map_err(db_error)?;
            r.permissions_granted += done.rows_affected() as usize;
        }
    }
    r.group_rules_imported = import_smart_groups(tx, body, &group_ids).await?;
    // Groups whose members follow rules: automatic groups are filled by the rules alone, and
    // members of checked groups are automatic so the rules can remove them.
    let ruled: HashMap<Uuid, bool> = sqlx::query_as::<_, (Uuid, bool)>(
        "SELECT id, kind = 'auto' FROM groups WHERE auto_rule IS NOT NULL",
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(db_error)?
    .into_iter()
    .collect();
    let leaders: HashSet<(i64, i64)> = body
        .groups
        .iter()
        .flat_map(|g| g.leaders.iter().map(move |u| (g.id, *u)))
        .collect();
    for m in &body.group_memberships {
        let (Some(group), Some(account)) = (group_ids.get(&m.group_id), accounts.get(&m.user_id))
        else {
            continue;
        };
        let source = match ruled.get(group) {
            Some(true) => continue,
            Some(false) => "automatic",
            // Manual: an admin granted it in AA, and it stays whatever the State.
            None => "manual",
        };
        let done = sqlx::query(
            "INSERT INTO group_memberships (group_id, account_id, is_manager, source)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (group_id, account_id) DO NOTHING",
        )
        .bind(group)
        .bind(account)
        .bind(leaders.contains(&(m.group_id, m.user_id)))
        .bind(source)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
        r.memberships_added += done.rows_affected() as usize;
    }
    for q in body.group_requests.iter().filter(|q| !q.leave) {
        let (Some(group), Some(account)) = (group_ids.get(&q.group_id), accounts.get(&q.user_id))
        else {
            continue;
        };
        let done = sqlx::query(
            "INSERT INTO group_requests (group_id, account_id, note)
             SELECT $1, $2, 'Imported from Alliance Auth'
             WHERE NOT EXISTS (SELECT 1 FROM group_requests
                               WHERE group_id = $1 AND account_id = $2 AND status = 'pending')
               AND NOT EXISTS (SELECT 1 FROM group_memberships WHERE group_id = $1 AND account_id = $2)",
        )
        .bind(group)
        .bind(account)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
        r.requests_added += done.rows_affected() as usize;
    }
    Ok(r)
}

/// `base`, or `base-2`, `base-3`… if taken. `table` is a fixed name, never input.
async fn free_slug(tx: &mut Tx<'_>, table: &'static str, base: &str) -> Result<String, AdminError> {
    let sql = match table {
        "states" => "SELECT EXISTS (SELECT 1 FROM states WHERE slug = $1)",
        _ => "SELECT EXISTS (SELECT 1 FROM groups WHERE slug = $1)",
    };
    for n in 1..1000 {
        let slug = if n == 1 {
            base.to_string()
        } else {
            let suffix = format!("-{n}");
            let head: String = base.chars().take(40 - suffix.len()).collect();
            format!("{}{suffix}", head.trim_end_matches('-'))
        };
        let taken: bool = sqlx::query_scalar(sql)
            .bind(&slug)
            .fetch_one(&mut **tx)
            .await
            .map_err(db_error)?;
        if !taken {
            return Ok(slug);
        }
    }
    Err(conflict("No free slug"))
}

// ---------------------------------------------------------------------------
// Routes
// ---------------------------------------------------------------------------

fn require_superadmin(viewer: &CurrentAccount) -> Result<(), AdminError> {
    if viewer.is_superadmin {
        Ok(())
    } else {
        Err((StatusCode::NOT_FOUND, "Not found".into()))
    }
}

#[derive(Serialize, sqlx::FromRow)]
struct ImportRow {
    id: Uuid,
    status: String,
    header: Value,
    uploaded_at: DateTime<Utc>,
    uploaded_by_name: Option<String>,
    decided_at: Option<DateTime<Utc>>,
    report: Option<Value>,
}

async fn list(
    State(state): State<AppState>,
    viewer: CurrentAccount,
) -> Result<Json<Vec<ImportRow>>, AdminError> {
    require_superadmin(&viewer)?;
    let rows = sqlx::query_as::<_, ImportRow>(concat!(
        "SELECT f.id, f.status, f.header, f.uploaded_at, f.decided_at, f.report,
        (SELECT character_name FROM characters c WHERE c.account_id = f.uploaded_by
         ORDER BY c.is_main DESC LIMIT 1) AS uploaded_by_name
     FROM import_files f",
        " ORDER BY f.uploaded_at DESC LIMIT 50"
    ))
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(rows))
}

async fn upload(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    file: Bytes,
) -> Result<(StatusCode, Json<Value>), AdminError> {
    require_superadmin(&viewer)?;
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let (header, _) = parse(&file).map_err(bad)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO import_files (header, file, uploaded_by) VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(json!(header))
    .bind(file.as_ref())
    .bind(viewer.account_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "import.uploaded",
        "import",
        id,
        json!({ "allianceauth": header.allianceauth, "counts": header.counts }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

async fn load(state: &AppState, id: Uuid) -> Result<(ImportRow, Option<Vec<u8>>), AdminError> {
    let row = sqlx::query_as::<_, ImportRow>(concat!(
        "SELECT f.id, f.status, f.header, f.uploaded_at, f.decided_at, f.report,
        (SELECT character_name FROM characters c WHERE c.account_id = f.uploaded_by
         ORDER BY c.is_main DESC LIMIT 1) AS uploaded_by_name
     FROM import_files f",
        " WHERE f.id = $1"
    ))
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?
    .ok_or_else(|| not_found("Import"))?;
    let file: Option<Vec<u8>> = sqlx::query_scalar("SELECT file FROM import_files WHERE id = $1")
        .bind(id)
        .fetch_one(&state.db)
        .await
        .map_err(db_error)?;
    Ok((row, file))
}

async fn preview(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, AdminError> {
    require_superadmin(&viewer)?;
    let (row, file) = load(&state, id).await?;
    let plan = match (row.status.as_str(), file) {
        ("uploaded", Some(file)) => {
            let (_, body) = parse(&file).map_err(bad)?;
            let mut tx = state.db.begin().await.map_err(db_error)?;
            let p = plan(&mut tx, &body).await?;
            tx.rollback().await.map_err(db_error)?;
            Some(p)
        }
        _ => None,
    };
    Ok(Json(json!({ "import": row, "plan": plan })))
}

#[derive(Deserialize)]
struct ApplyInput {
    /// AA permission → the Sovrel permissions to grant in its place.
    #[serde(default)]
    permissions: BTreeMap<String, Vec<String>>,
}

async fn apply(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<ApplyInput>,
) -> Result<Json<Report>, AdminError> {
    require_superadmin(&viewer)?;
    session::require_same_origin(&headers, &state.config.public_origin())?;
    crate::mfa::require_step_up(&state, &viewer, crate::mfa::Level::Any, "import.apply").await?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let file: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT file FROM import_files WHERE id = $1 AND status = 'uploaded' FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?
    .flatten();
    let file = file.ok_or_else(|| conflict("This import was already applied or discarded"))?;
    let (header, body) = parse(&file).map_err(bad)?;
    let report = run(&mut tx, &body, id, &input.permissions).await?;
    sqlx::query(
        "UPDATE import_files SET status = 'applied', file = NULL, decided_by = $2, decided_at = NOW(),
                report = $3 WHERE id = $1",
    )
    .bind(id)
    .bind(viewer.account_id)
    .bind(json!(report))
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "import.applied",
        "import",
        id,
        json!({ "allianceauth": header.allianceauth, "report": report, "permissions": input.permissions }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    // Place every account by the new State rules.
    if let Err(e) = crate::state_engine::reevaluate_all(&state.db).await {
        tracing::error!(error = %e, "State re-evaluation after import failed");
    }
    Ok(Json(report))
}

async fn discard(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    require_superadmin(&viewer)?;
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let done = sqlx::query(
        "UPDATE import_files SET status = 'discarded', file = NULL, decided_by = $2, decided_at = NOW()
         WHERE id = $1 AND status = 'uploaded'",
    )
    .bind(id)
    .bind(viewer.account_id)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    if done.rows_affected() == 0 {
        return Err(not_found("Import"));
    }
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "import.discarded",
        "import",
        id,
        json!({}),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Smart groups (AA Secure Groups) to Sovrel rules
// ---------------------------------------------------------------------------

use crate::smart_groups::{Leaf, Rule, Which};

fn ids(fields: &serde_json::Map<String, Value>, key: &str) -> Vec<i64> {
    match fields.get(key) {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_i64).collect(),
        Some(v) => v.as_i64().into_iter().collect(),
        None => vec![],
    }
}

fn flag(fields: &serde_json::Map<String, Value>, key: &str) -> bool {
    fields.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn negate(rule: Rule, yes: bool) -> Rule {
    if yes {
        Rule::Not {
            not: Box::new(rule),
        }
    } else {
        rule
    }
}

/// AA's exempt lists: a pilot whose main is in one of them passes anyway.
fn with_exempt(rule: Rule, fields: &serde_json::Map<String, Value>) -> Rule {
    let corporations = ids(fields, "exempt_corporations");
    let alliances = ids(fields, "exempt_alliances");
    if corporations.is_empty() && alliances.is_empty() {
        return rule;
    }
    Rule::Any {
        any: vec![
            rule,
            Rule::Leaf(Leaf::Affiliation {
                characters: Which::Main,
                corporations,
                alliances,
                factions: vec![],
            }),
        ],
    }
}

/// One AA smart filter as a Sovrel rule. `Ok(None)`: it always passes. `Err`: no Sovrel rule.
fn map_filter(
    f: &AaSmartFilter,
    all: &[AaSmartFilter],
    group_of: &dyn Fn(i64) -> Option<Uuid>,
    depth: usize,
) -> Result<Option<Rule>, String> {
    let label = || {
        let name = f
            .fields
            .as_ref()
            .and_then(|x| x.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("");
        format!("{}.{} {name}", f.app, f.model).trim().to_string()
    };
    let Some(fields) = &f.fields else {
        return Err(format!("{} (its settings are gone in AA)", label()));
    };
    let affiliation = |corporations, alliances, factions| {
        Rule::Leaf(Leaf::Affiliation {
            characters: Which::Any,
            corporations,
            alliances,
            factions,
        })
    };
    let rule = match (f.app.as_str(), f.model.as_str()) {
        ("securegroups", "altcorpfilter") => {
            with_exempt(affiliation(ids(fields, "alt_corp"), vec![], vec![]), fields)
        }
        ("securegroups", "altalliancefilter") => {
            with_exempt(affiliation(vec![], ids(fields, "alt_alli"), vec![]), fields)
        }
        ("securegroups", "altfactionfilter") => {
            affiliation(vec![], vec![], ids(fields, "alt_faction"))
        }
        ("securegroups", "useringroupfilter") => {
            let groups: Vec<Rule> = ids(fields, "groups")
                .into_iter()
                .filter_map(group_of)
                .map(|group| Rule::Leaf(Leaf::InGroup { group }))
                .collect();
            if groups.is_empty() {
                return Err(format!("{} (its groups weren't imported)", label()));
            }
            let any = with_exempt(Rule::Any { any: groups }, fields);
            negate(any, flag(fields, "reversed_logic"))
        }
        ("securegroups", "discordactivefilter") => Rule::Leaf(Leaf::Discord),
        ("charlink", "compliancefilter") => {
            negate(Rule::Leaf(Leaf::FullyShared), flag(fields, "negate"))
        }
        ("afat", "fatsintimefilter") => {
            let count = fields
                .get("fats_needed")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let days = fields.get("days").and_then(Value::as_i64).unwrap_or(30);
            if count <= 0 {
                return Ok(None);
            }
            Rule::Leaf(Leaf::Paps {
                count: count.clamp(1, 1000) as i32,
                days: days.clamp(1, 365) as i32,
            })
        }
        ("securegroups", "filterexpression") if depth < 3 => {
            let term = |key: &str| -> Result<Option<Rule>, String> {
                let id = fields.get(key).and_then(Value::as_i64);
                match id.and_then(|id| all.iter().find(|x| x.id == id)) {
                    Some(t) => map_filter(t, all, group_of, depth + 1),
                    None => Err(format!("{} (a term is missing)", label())),
                }
            };
            let (a, b) = (term("first_term")?, term("second_term")?);
            let op = fields.get("operator").and_then(Value::as_str).unwrap_or("");
            let rule = match (op.to_lowercase().as_str(), a, b) {
                ("and", Some(a), Some(b)) => Rule::All { all: vec![a, b] },
                ("and", Some(x), None) | ("and", None, Some(x)) => x,
                ("or", Some(a), Some(b)) => Rule::Any { any: vec![a, b] },
                ("and", None, None) | ("or", _, _) => return Ok(None),
                _ => return Err(format!("{} (operator {op})", label())),
            };
            negate(rule, flag(fields, "negate_result"))
        }
        _ => return Err(label()),
    };
    rule.validate().map_err(|e| format!("{} ({e})", label()))?;
    Ok(Some(rule))
}

/// A smart group's rules (all its filters must pass), and the filters left out.
fn smart_rule(
    g: &AaSmartGroup,
    filters: &[AaSmartFilter],
    group_of: &dyn Fn(i64) -> Option<Uuid>,
) -> (Option<Rule>, Vec<String>) {
    if !g.enabled {
        return (None, vec!["disabled in Alliance Auth".into()]);
    }
    let mut rules = Vec::new();
    let mut skipped = Vec::new();
    for id in &g.filters {
        match filters.iter().find(|f| f.id == *id) {
            Some(f) => match map_filter(f, filters, group_of, 0) {
                Ok(Some(r)) => rules.push(r),
                Ok(None) => {}
                Err(e) => skipped.push(e),
            },
            None => skipped.push(format!("filter {id} (missing from the export)")),
        }
    }
    let rule = (!rules.is_empty()).then_some(Rule::All { all: rules });
    (rule, skipped)
}

fn smart_grace(g: &AaSmartGroup, filters: &[AaSmartFilter]) -> i16 {
    if !g.can_grace {
        return 0;
    }
    let days = g
        .filters
        .iter()
        .filter_map(|id| filters.iter().find(|f| f.id == *id))
        .map(|f| f.grace_period)
        .max()
        .unwrap_or(0);
    days.clamp(0, i64::from(crate::smart_groups::MAX_GRACE_DAYS)) as i16
}

/// Names for describing imported rules: AA group names and the exported EVE names.
fn smart_names(body: &Body, uuid_of: impl Fn(i64) -> Uuid) -> crate::smart_groups::Names {
    let entities = body
        .smart_filter_names
        .iter()
        .filter_map(|(id, n)| Some((id.parse().ok()?, n.name.clone()?)))
        .collect();
    let groups = body
        .groups
        .iter()
        .map(|g| (uuid_of(g.id), g.name.clone()))
        .collect();
    crate::smart_groups::Names::new(entities, groups, HashMap::new())
}

/// Sets the rules of smart groups that have none in Sovrel yet, before members are imported.
/// Returns how many groups got rules.
async fn import_smart_groups(
    tx: &mut Tx<'_>,
    body: &Body,
    group_ids: &HashMap<i64, Uuid>,
) -> Result<usize, AdminError> {
    for (id, n) in &body.smart_filter_names {
        let (Ok(id), Some(name)) = (id.parse::<i64>(), &n.name) else {
            continue;
        };
        if !matches!(n.category.as_str(), "corporation" | "alliance" | "faction") {
            continue;
        }
        sqlx::query(
            "INSERT INTO eve_entity_names (id, category, name) VALUES ($1, $2, $3)
             ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(&n.category)
        .bind(name)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    }
    let group_of = |aa: i64| group_ids.get(&aa).copied();
    let mut done = 0;
    for s in &body.smart_groups {
        let Some(group) = group_ids.get(&s.group_id) else {
            continue;
        };
        let (Some(rule), _) = smart_rule(s, &body.smart_filters, &group_of) else {
            continue;
        };
        let set = sqlx::query(
            "UPDATE groups SET auto_rule = $2, grace_days = $3,
                    kind = CASE WHEN $4 THEN 'auto'::group_kind ELSE kind END, updated_at = NOW()
             WHERE id = $1 AND auto_rule IS NULL",
        )
        .bind(group)
        .bind(serde_json::to_value(&rule).map_err(|e| bad(e.to_string()))?)
        .bind(smart_grace(s, &body.smart_filters))
        .bind(s.auto_group)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
        if set.rows_affected() == 0 {
            continue;
        }
        // Members imported earlier, before the group had rules.
        sqlx::query(
            "UPDATE group_memberships SET source = 'automatic'
             WHERE group_id = $1 AND added_by IS NULL",
        )
        .bind(group)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
        done += 1;
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(internal: bool, hidden: bool, open: bool) -> AaGroup {
        AaGroup {
            id: 1,
            name: "x".into(),
            description: String::new(),
            internal,
            hidden,
            open,
            states: vec![],
            leaders: vec![],
            permissions: vec![],
        }
    }

    #[test]
    fn smart_filters_become_rules() {
        let f = |id, app: &str, model: &str, fields: Value| AaSmartFilter {
            id,
            app: app.into(),
            model: model.into(),
            grace_period: 5,
            fields: fields.as_object().cloned(),
        };
        let filters = vec![
            f(
                1,
                "securegroups",
                "altcorpfilter",
                json!({ "alt_corp": 98641682, "exempt_alliances": [99000001], "exempt_corporations": [] }),
            ),
            f(2, "charlink", "compliancefilter", json!({ "negate": true })),
            f(
                3,
                "afat",
                "fatsintimefilter",
                json!({ "days": 30, "fats_needed": 0 }),
            ),
            f(
                4,
                "securegroups",
                "useringroupfilter",
                json!({ "groups": [7], "reversed_logic": true }),
            ),
            f(5, "memberaudit", "skillfilter", json!({ "name": "Caps" })),
            f(
                6,
                "securegroups",
                "filterexpression",
                json!({ "first_term": 2, "second_term": 1, "operator": "xor" }),
            ),
        ];
        let group = Uuid::from_u128(7);
        let group_of = |aa: i64| (aa == 7).then_some(group);
        let g = AaSmartGroup {
            group_id: 1,
            auto_group: true,
            enabled: true,
            can_grace: true,
            filters: vec![1, 2, 3, 4, 5, 6],
        };
        let (rule, skipped) = smart_rule(&g, &filters, &group_of);
        let rule = rule.expect("rules");
        let Rule::All { all } = &rule else {
            panic!("all of")
        };
        assert_eq!(
            all.len(),
            3,
            "corp, not shared, not in group; PAPs 0 always pass"
        );
        assert!(
            matches!(&all[0], Rule::Any { .. }),
            "exempt alliance makes an any-of"
        );
        assert!(matches!(&all[1], Rule::Not { .. }));
        assert!(matches!(&all[2], Rule::Not { .. }));
        assert_eq!(skipped.len(), 2, "{skipped:?}");
        assert!(skipped[0].starts_with("memberaudit.skillfilter"));
        assert!(skipped[1].contains("xor"));
        assert_eq!(smart_grace(&g, &filters), 5);
        assert_eq!(
            smart_grace(
                &AaSmartGroup {
                    can_grace: false,
                    ..g
                },
                &filters
            ),
            0
        );
        let off = AaSmartGroup {
            group_id: 2,
            auto_group: false,
            enabled: false,
            can_grace: false,
            filters: vec![1],
        };
        assert!(smart_rule(&off, &filters, &group_of).0.is_none());
    }

    #[test]
    fn group_kinds() {
        assert_eq!(group_kind(&group(true, false, true)), "hidden");
        assert_eq!(group_kind(&group(false, true, false)), "hidden");
        assert_eq!(group_kind(&group(false, false, true)), "open");
        assert_eq!(group_kind(&group(false, false, false)), "requestable");
    }

    #[test]
    fn slugs_are_valid() {
        assert_eq!(slugify("High-Sec Division"), "high-sec-division");
        assert_eq!(slugify("  CEO!! "), "ceo");
        assert_eq!(slugify("Ωmega"), "mega");
        assert_eq!(slugify("***"), "imported");
        let long = slugify(&"a b ".repeat(30));
        assert!(long.len() <= 40 && !long.ends_with('-'));
    }

    #[test]
    fn suggestions_are_real_permissions() {
        // Every suggestion must be a code the catalogue has (migrations insert them).
        let known = [
            "groups.members.manage",
            "hr.audit.view",
            "hr.applications.act",
            "blacklist.manage",
            "reporter.manage",
            "ops.srp.approve",
            "ops.fleets.manage",
            "ops.buyback.manage",
            "ops.doctrines.manage",
            "ops.timers.manage",
        ];
        for aa in [
            "auth.group_management",
            "corptools.global_hr",
            "aa_bb.recruiter_access",
            "aa_bb.can_blacklist_characters",
            "aa_reporter.manage_config",
            "aasrp.manage_srp",
            "afat.manage_afat",
            "buybackprogram.manage_programs",
            "fittings.manage",
            "timerboard.timer_management",
        ] {
            assert!(!suggest(aa).is_empty(), "{aa}");
            for s in suggest(aa) {
                assert!(known.contains(s), "{s}");
            }
        }
        assert!(suggest("afat.basic_access").is_empty());
        assert!(is_model_permission("fittings.view_fitting"));
        assert!(!is_model_permission("fittings.manage"));
    }

    fn file(header: Value, body: &[u8]) -> Vec<u8> {
        let mut raw = serde_json::to_vec(&header).unwrap();
        raw.push(b'\n');
        raw.extend_from_slice(body);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, &raw).unwrap();
        gz.finish().unwrap()
    }

    #[test]
    fn files_are_checked() {
        let body = br#"{"users":[{"id":1,"username":"a"}]}"#;
        let sum = hex::encode(Sha256::digest(body));
        let ok = file(
            json!({"format": FORMAT, "version": 1, "body_sha256": sum}),
            body,
        );
        let (_, b) = parse(&ok).unwrap();
        assert_eq!(b.users.len(), 1);
        assert!(b.users[0].is_active);

        let bad_sum = file(
            json!({"format": FORMAT, "version": 1, "body_sha256": "00"}),
            body,
        );
        assert!(parse(&bad_sum).unwrap_err().contains("checksum"));
        let bad_version = file(
            json!({"format": FORMAT, "version": 9, "body_sha256": sum}),
            body,
        );
        assert!(parse(&bad_version).unwrap_err().contains("version 9"));
        let other = file(
            json!({"format": "x", "version": 1, "body_sha256": sum}),
            body,
        );
        assert!(parse(&other).is_err());
        assert!(parse(b"not gzip").is_err());
    }
}
