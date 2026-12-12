// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Automatic tokens: ESI scopes grouped into plain-language categories (migration 0011,
//! docs/design/coalition-structure.md → Tokens).
//!
//! - **Sign-in asks for the minimum** (`docs/design/scope-model.md`): the required identity
//!   category only, after one disclosure screen (`POST /sso/start`).
//! - **Each category is asked for when it's needed.** A pilot grants a category for one
//!   character from its section (`POST /sso/start` with `grant`), or ticks several on
//!   Characters and grants them all with one EVE sign-in (`grant=skills,wallet`). Leadership sets each category's
//!   level on Admin → Organisation (`system_config` key `org.scope_categories`): `off` (never
//!   asked), `optional` (the default) or `requested`. An HR application (`hr=1`) asks for every
//!   category that isn't off.
//! - **Pilots restrict afterwards.** On Characters each category has a switch per character.
//!   Off: a `scope_restrictions` row is written, the category's scopes leave the token's
//!   `granted_scopes` at once (Sovrel and leadership stop using them), and later sign-ins strip
//!   them again. On: the row goes; scopes CCP still grants come straight back, others need one
//!   more sign-in with that character.
//! - `esi_tokens.ccp_scopes` is what CCP granted; `granted_scopes` is what Sovrel may use.

use crate::{
    AppState,
    admin::{AdminError, audit, bad, db_error},
    client_ip::ClientIp,
    session::{self, CurrentAccount},
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::{BTreeMap, BTreeSet};

pub const CONFIG_KEY: &str = "org.scope_categories";

/// Names of player structures the character can dock at. Requested with Skills & clones,
/// but a token may omit it: skills and clones still load, and the page asks the pilot to grant it.
pub const STRUCTURE_NAMES_SCOPE: &str = "esi-universe.read_structures.v1";

/// Searching stations and structures by name (`/characters/{id}/search`). The Find stations and
/// structures category; structure names ride along with it, so results can be named.
pub const SEARCH_STRUCTURES_SCOPE: &str = "esi-search.search_structures.v1";

pub struct Category {
    pub key: &'static str,
    pub label: &'static str,
    /// What it lets Sovrel read, in the pilot's words.
    pub description: &'static str,
    /// Who can see the data.
    pub who: &'static str,
    /// Private data under CCP's developer policy: needs explicit opt-in.
    pub sensitive: bool,
    /// Always requested, can't be switched off: Sovrel doesn't work without it.
    pub required: bool,
    pub scopes: &'static [&'static str],
}

const LEADERS: &str = "Leaders of your corporation, alliance and coalition";

pub const CATEGORIES: &[Category] = &[
    Category {
        key: "core",
        label: "Identity & corporation roles",
        description: "Your name, corporation and alliance, and whether you hold roles such as Director.",
        who: "Everyone in your organisation sees your name and corp; roles decide who leads a page",
        sensitive: false,
        required: true,
        scopes: &["publicData", "esi-characters.read_corporation_roles.v1"],
    },
    Category {
        key: "skills",
        label: "Skills & clones",
        description: "Skill points, the training queue, jump clones, implants, and the names of structures those clones use.",
        who: LEADERS,
        sensitive: false,
        required: false,
        scopes: &[
            "esi-skills.read_skills.v1",
            "esi-skills.read_skillqueue.v1",
            "esi-clones.read_clones.v1",
            "esi-clones.read_implants.v1",
        ],
    },
    Category {
        key: "location",
        label: "Location & ship",
        description: "Where you are, the ship you're flying and whether you're online.",
        who: LEADERS,
        sensitive: true,
        required: false,
        scopes: &[
            "esi-location.read_location.v1",
            "esi-location.read_ship_type.v1",
            "esi-location.read_online.v1",
        ],
    },
    Category {
        key: "contacts",
        label: "Contacts & standings",
        description: "Your contact list and your standings with NPC factions.",
        who: LEADERS,
        sensitive: false,
        required: false,
        scopes: &[
            "esi-characters.read_contacts.v1",
            "esi-characters.read_standings.v1",
        ],
    },
    Category {
        key: "killmails",
        label: "Killmails",
        description: "Your kills and losses.",
        who: LEADERS,
        sensitive: false,
        required: false,
        scopes: &["esi-killmails.read_killmails.v1"],
    },
    Category {
        key: "corp_contacts",
        label: "Corp & alliance contacts",
        description: "Your corporation's and alliance's contact lists, if your roles allow it. Used to recognise allies (blues).",
        who: "Sovrel only, to decide who counts as an ally",
        sensitive: false,
        required: false,
        scopes: &[
            "esi-corporations.read_contacts.v1",
            "esi-alliances.read_contacts.v1",
        ],
    },
    Category {
        key: "wallet",
        label: "Wallet",
        description: "Your ISK balance, wallet journal and transactions.",
        who: LEADERS,
        sensitive: true,
        required: false,
        scopes: &["esi-wallet.read_character_wallet.v1"],
    },
    Category {
        key: "assets",
        label: "Assets",
        description: "The items and ships you own, and where they are.",
        who: LEADERS,
        sensitive: true,
        required: false,
        scopes: &["esi-assets.read_assets.v1"],
    },
    Category {
        key: "contracts",
        label: "Contracts",
        description: "Contracts you issued or received.",
        who: LEADERS,
        sensitive: true,
        required: false,
        scopes: &["esi-contracts.read_character_contracts.v1"],
    },
    Category {
        key: "market",
        label: "Market orders",
        description: "Your open buy and sell orders, and the last 90 days of finished ones.",
        who: LEADERS,
        sensitive: true,
        required: false,
        scopes: &["esi-markets.read_character_orders.v1"],
    },
    Category {
        key: "notifications",
        label: "Notifications",
        description: "Your in-game notifications: structure alerts, war declarations, corp applications and the like.",
        who: LEADERS,
        sensitive: true,
        required: false,
        scopes: &["esi-characters.read_notifications.v1"],
    },
    Category {
        key: "mail",
        label: "EVE Mail",
        description: "Your in-game mail. Leaders can open and read a mail; every mail they open is logged.",
        who: LEADERS,
        sensitive: true,
        required: false,
        scopes: &["esi-mail.read_mail.v1"],
    },
    Category {
        key: "fleets",
        label: "Fleet command",
        description: "The fleet you are in, and, when you are its boss, who is in it. Only needed to record PAPs for a fleet you run.",
        who: "Sovrel only: it records a PAP for each pilot in your fleet. Leaders see those PAPs",
        sensitive: false,
        required: false,
        scopes: &[crate::fleets::FLEET_SCOPE],
    },
    Category {
        key: "fittings",
        label: "Fittings",
        description: "Your saved ship fittings in game: read them to add one to a doctrine, and save doctrine fits to them.",
        who: "Sovrel only, and only when you ask: it reads a fitting you pick, or saves a fit you choose",
        sensitive: false,
        required: false,
        scopes: &[crate::doctrines::READ_SCOPE, crate::doctrines::WRITE_SCOPE],
    },
    Category {
        key: "places",
        label: "Find stations and structures",
        description: "Search stations and the structures you can dock at by name, for example to pick where buyback contracts go.",
        who: "Nobody: Sovrel only uses it when you search for a place",
        sensitive: false,
        required: false,
        scopes: &[SEARCH_STRUCTURES_SCOPE],
    },
];

pub fn category(key: &str) -> Option<&'static Category> {
    CATEGORIES.iter().find(|c| c.key == key)
}

/// How much the organisation wants a category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Never asked for, not even by an HR application. Its sections are hidden.
    Off,
    /// A pilot can grant it from its section. The default.
    Optional,
    /// Optional, and pilots are reminded until they grant or decline it.
    Requested,
}

/// What is stored under `org.scope_categories`.
#[derive(Debug, PartialEq)]
pub enum ScopeChoice {
    /// No row, or a value that can't be read: every category is optional.
    Unset,
    /// Levels an admin saved. A category missing from the map is optional.
    Saved(BTreeMap<String, Level>),
}

/// Reads the stored value. A map of category → level is the current format. A list of keys is
/// the format before levels: each listed category is requested, the rest optional.
pub fn parse_scope_choice(value: Option<&serde_json::Value>) -> ScopeChoice {
    let Some(v) = value else {
        return ScopeChoice::Unset;
    };
    if let Ok(levels) = serde_json::from_value::<BTreeMap<String, Level>>(v.clone()) {
        return ScopeChoice::Saved(levels);
    }
    match serde_json::from_value::<Vec<String>>(v.clone()) {
        Ok(keys) => ScopeChoice::Saved(keys.into_iter().map(|k| (k, Level::Requested)).collect()),
        Err(_) => ScopeChoice::Unset,
    }
}

/// The levels an admin set by hand (`docs/design/scopes-follow-features.md`). A category missing
/// from the map is automatic.
pub async fn saved_choice<'e, E: sqlx::PgExecutor<'e>>(db: E) -> Result<ScopeChoice, sqlx::Error> {
    let stored: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM system_config WHERE key = $1")
            .bind(CONFIG_KEY)
            .fetch_optional(db)
            .await?;
    Ok(parse_scope_choice(stored.as_ref()))
}

/// What needs each category now: modules that are on, and enabled apps and add-ons that borrow
/// it. Each reason is a name to show ("Fleets and PAPs module", "Wormies app", "zKill feed
/// add-on").
pub async fn needs(db: &PgPool) -> Result<BTreeMap<&'static str, Vec<String>>, sqlx::Error> {
    let mut out: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    let on = crate::modules::states(db).await?;
    for m in crate::modules::MODULES {
        if on.get(m.key) == Some(&true) {
            for c in m.categories {
                if let Some(cat) = category(c) {
                    out.entry(cat.key)
                        .or_default()
                        .push(format!("{} module", m.label));
                }
            }
        }
    }
    let apps: Vec<(String, Vec<String>)> = sqlx::query_as(
        "SELECT name, esi_categories FROM oidc_clients
         WHERE enabled AND cardinality(esi_categories) > 0 ORDER BY name",
    )
    .fetch_all(db)
    .await?;
    for (name, cats) in apps {
        for c in cats {
            if let Some(cat) = category(&c) {
                out.entry(cat.key).or_default().push(format!("{name} app"));
            }
        }
    }
    let addons: Vec<(String, serde_json::Value)> = sqlx::query_as(
        "SELECT name, manifest->'sovrel'->'esi_categories' FROM addons
         WHERE status = 'enabled'
           AND jsonb_array_length(COALESCE(manifest->'sovrel'->'esi_categories', '[]')) > 0
         ORDER BY name",
    )
    .fetch_all(db)
    .await?;
    for (name, cats) in addons {
        let cats: Vec<String> = serde_json::from_value(cats).unwrap_or_default();
        for c in cats {
            if let Some(cat) = category(&c) {
                out.entry(cat.key)
                    .or_default()
                    .push(format!("{name} add-on"));
            }
        }
    }
    Ok(out)
}

/// The effective levels: hand-set ones as set, every other category Requested while something
/// needs it and Optional otherwise.
pub fn effective(saved: ScopeChoice, needed: &BTreeMap<&'static str, Vec<String>>) -> ScopeChoice {
    let mut levels = match saved {
        ScopeChoice::Saved(levels) => levels,
        ScopeChoice::Unset => BTreeMap::new(),
    };
    for key in needed.keys() {
        levels.entry((*key).to_string()).or_insert(Level::Requested);
    }
    if levels.is_empty() {
        ScopeChoice::Unset
    } else {
        ScopeChoice::Saved(levels)
    }
}

/// The effective level of every category: what sign-in, grants and reminders use.
pub async fn scope_choice(db: &PgPool) -> Result<ScopeChoice, sqlx::Error> {
    let saved = saved_choice(db).await?;
    Ok(effective(saved, &needs(db).await?))
}

/// The level of one category. Required categories are always requested.
pub fn level_of(choice: &ScopeChoice, key: &str) -> Level {
    if category(key).is_some_and(|c| c.required) {
        return Level::Requested;
    }
    match choice {
        ScopeChoice::Unset => Level::Optional,
        ScopeChoice::Saved(levels) => levels.get(key).copied().unwrap_or(Level::Optional),
    }
}

/// Categories that aren't off: what sections show and pilots may grant.
pub async fn enabled_categories(db: &PgPool) -> Result<Vec<&'static str>, sqlx::Error> {
    Ok(categories_for(&scope_choice(db).await?))
}

fn categories_for(choice: &ScopeChoice) -> Vec<&'static str> {
    CATEGORIES
        .iter()
        .filter(|c| level_of(choice, c.key) != Level::Off)
        .map(|c| c.key)
        .collect()
}

/// Whether a pilot may grant this category from its section.
pub fn grantable(choice: &ScopeChoice, key: &str) -> bool {
    category(key).is_some_and(|c| !c.required) && level_of(choice, key) != Level::Off
}

pub fn scopes_of(keys: &[&str]) -> Vec<String> {
    let mut out = BTreeSet::new();
    for key in keys {
        if let Some(c) = category(key) {
            out.extend(c.scopes.iter().map(|s| (*s).to_string()));
        }
    }
    // Structure names ride along with skills. They are not in that category's required
    // list: an older token without them still shows skills and clones.
    if keys.contains(&"skills") || keys.contains(&"places") {
        out.insert(STRUCTURE_NAMES_SCOPE.to_string());
    }
    out.into_iter().collect()
}

/// Every scope in the catalogue. Sorted.
#[cfg(test)]
pub fn all_scopes() -> Vec<String> {
    let keys: Vec<&str> = CATEGORIES.iter().map(|c| c.key).collect();
    scopes_of(&keys)
}

/// The required identity category's scopes: what every sign-in asks for.
pub fn identity_scopes() -> Vec<String> {
    let keys: Vec<&str> = CATEGORIES
        .iter()
        .filter(|c| c.required)
        .map(|c| c.key)
        .collect();
    scopes_of(&keys)
}

/// What a sign-in asks CCP for: the identity category. `hr_apply` asks for every category that
/// isn't off; applying through HR is the one path that asks for all of them at once.
pub fn sign_in_scope_list(choice: &ScopeChoice, hr_apply: bool) -> Vec<String> {
    if hr_apply {
        return scopes_of(&categories_for(choice));
    }
    identity_scopes()
}

pub async fn sign_in_scopes(db: &PgPool, hr_apply: bool) -> Result<Vec<String>, sqlx::Error> {
    Ok(sign_in_scope_list(&scope_choice(db).await?, hr_apply))
}

/// What a grant asks CCP for: the scopes the character may use now plus every chosen
/// category's. CCP replaces the whole token, so asking for the chosen categories alone would
/// drop the others.
pub fn grant_scope_list(usable_now: &[String], keys: &[&str]) -> Vec<String> {
    let mut out: BTreeSet<String> = usable_now.iter().cloned().collect();
    out.extend(identity_scopes());
    out.extend(scopes_of(keys));
    out.into_iter().collect()
}

/// The categories of a grant, from a comma-separated list (`skills,wallet`). One key is the
/// single-category form. Known keys only, each once, in catalogue order; `None` if any key is
/// unknown or the list is empty.
pub fn parse_grant_keys(raw: &str) -> Option<Vec<&'static str>> {
    let asked: BTreeSet<&str> = raw
        .split(',')
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .collect();
    if asked.is_empty() || asked.iter().any(|k| category(k).is_none()) {
        return None;
    }
    Some(
        CATEGORIES
            .iter()
            .filter(|c| asked.contains(c.key))
            .map(|c| c.key)
            .collect(),
    )
}

/// A grant's categories, checked against the organisation's levels: each must be grantable.
pub fn grant_keys(choice: &ScopeChoice, raw: &str) -> Option<Vec<&'static str>> {
    parse_grant_keys(raw).filter(|keys| keys.iter().all(|k| grantable(choice, k)))
}

/// Whether every scope of the category is in the grant.
pub fn category_granted(key: &str, scopes: &[String]) -> bool {
    category(key).is_some_and(|c| c.scopes.iter().all(|s| scopes.iter().any(|g| g == s)))
}

/// The scopes Sovrel may use: CCP's grant minus the scopes of restricted categories.
pub fn usable(ccp_scopes: &[String], restricted: &[String]) -> Vec<String> {
    let mut blocked: BTreeSet<&str> = restricted
        .iter()
        .filter_map(|k| category(k))
        .flat_map(|c| c.scopes.iter().copied())
        .collect();
    if restricted.iter().any(|k| k == "skills") {
        blocked.insert(STRUCTURE_NAMES_SCOPE);
    }
    let mut out: Vec<String> = ccp_scopes
        .iter()
        .filter(|s| !blocked.contains(s.as_str()))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    out.sort();
    out
}

pub async fn restricted_categories<'e, E: sqlx::PgExecutor<'e>>(
    db: E,
    character_id: i64,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT category FROM scope_restrictions WHERE character_id = $1 ORDER BY category",
    )
    .bind(character_id)
    .fetch_all(db)
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/sign-in/disclosure", get(disclosure))
        .route("/admin/org/scopes", get(admin_get).put(admin_put))
        .route("/characters/{id}/categories", post(set_categories))
        .route("/characters/{id}/categories/{key}", post(set_category))
        .route(
            "/characters/{id}/categories/{key}/decline",
            post(decline_category),
        )
}

// ---------------------------------------------------------------------------
// GET /api/v1/sign-in/disclosure — public: what signing in shares, and with whom
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct CategoryView {
    key: &'static str,
    label: &'static str,
    description: &'static str,
    who: &'static str,
    sensitive: bool,
    required: bool,
    scopes: &'static [&'static str],
}

impl From<&'static Category> for CategoryView {
    fn from(c: &'static Category) -> Self {
        Self {
            key: c.key,
            label: c.label,
            description: c.description,
            who: c.who,
            sensitive: c.sensitive,
            required: c.required,
            scopes: c.scopes,
        }
    }
}

#[derive(Serialize)]
struct VettingNotice {
    label: &'static str,
    description: &'static str,
    who: &'static str,
}

const VETTING: VettingNotice = VettingNotice {
    label: "Background checks",
    description: "Leadership and HR review the data you share for hostile ties, undisclosed alts and similar patterns. You are not shown your own report. Switching a category off stops new checks on it and deletes that data; reports already made from it are kept as a record until they expire (at most a year).",
    who: "Superadmins, HR, and your unit's leaders, unless you hold a higher post than they do",
};

#[derive(Serialize)]
struct Disclosure {
    /// The coalition / alliance / corp this Sovrel serves, if set up.
    org_name: Option<String>,
    policy_version: String,
    /// What this request asks CCP for: the identity category for a sign-in, the chosen
    /// categories for a grant, every category that isn't off for an HR application.
    categories: Vec<CategoryView>,
    /// Every category that isn't off, with its level: what a pilot may grant later.
    available: Vec<AvailableCategory>,
    /// Not an ESI scope: what the background checks do with data the pilot shares.
    vetting: VettingNotice,
    /// How long background-check findings are kept after they were last seen (Thresholds).
    report_retention_days: i64,
}

#[derive(Serialize)]
struct AvailableCategory {
    #[serde(flatten)]
    category: CategoryView,
    level: Level,
}

#[derive(Deserialize)]
struct DisclosureQuery {
    /// `hr` is the application flow. It shows every category and sets a short-lived cookie
    /// that `POST /sso/start` requires before it will ask CCP for all of them.
    flow: Option<String>,
    /// A grant: the categories the pilot is about to share, comma-separated (`skills,wallet`).
    category: Option<String>,
}

async fn disclosure(
    State(state): State<AppState>,
    Query(q): Query<DisclosureQuery>,
) -> Result<(HeaderMap, Json<Disclosure>), AdminError> {
    let hr = q.flow.as_deref() == Some("hr");
    let db = &state.db;
    let choice = scope_choice(db).await.map_err(db_error)?;
    let asked: Vec<&'static str> = match (&q.category, hr) {
        (Some(keys), false) => {
            grant_keys(&choice, keys).ok_or_else(|| bad("That category can't be granted here"))?
        }
        (None, true) => categories_for(&choice),
        (None, false) => CATEGORIES
            .iter()
            .filter(|c| c.required)
            .map(|c| c.key)
            .collect(),
        (Some(_), true) => return Err(bad("Choose either an HR application or a category")),
    };
    let categories: Vec<CategoryView> = asked
        .iter()
        .filter_map(|k| category(k))
        .map(CategoryView::from)
        .collect();
    let available = categories_for(&choice)
        .iter()
        .filter_map(|k| category(k))
        .map(|c| AvailableCategory {
            category: CategoryView::from(c),
            level: level_of(&choice, c.key),
        })
        .collect();
    let org_name: Option<String> =
        sqlx::query_scalar("SELECT name FROM org_units WHERE parent_id IS NULL")
            .fetch_optional(db)
            .await
            .map_err(db_error)?;
    let report_retention_days = crate::reporter::load_config(db)
        .await
        .map_err(db_error)?
        .retention();
    let mut headers = HeaderMap::new();
    if hr
        && let Ok(value) =
            crate::sso::hr_apply_cookie(&state.vault, state.config.is_https()).parse()
    {
        headers.insert(axum::http::header::SET_COOKIE, value);
    }
    Ok((
        headers,
        Json(Disclosure {
            org_name,
            policy_version: state.config.consent_policy_version.clone(),
            categories,
            available,
            vetting: VETTING,
            report_retention_days,
        }),
    ))
}

// ---------------------------------------------------------------------------
// Admin: each category's level
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct AdminScopes {
    categories: Vec<CategoryView>,
    /// Requested categories, including the required ones.
    enabled: Vec<&'static str>,
    levels: BTreeMap<&'static str, Level>,
    /// Levels set by hand. Every other category is automatic.
    manual: BTreeMap<&'static str, Level>,
    /// What makes each automatic category Requested.
    needed_by: BTreeMap<&'static str, Vec<String>>,
    /// Every scope Sovrel may ask for (each category that isn't off), plus the corporation
    /// wallet one; the EVE application must allow all of them.
    requested_scopes: Vec<String>,
}

async fn admin_get(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<AdminScopes>, AdminError> {
    account
        .require(crate::org::PERMISSION)
        .map_err(|(s, m)| (s, m.to_string()))?;
    let saved = saved_choice(&state.db).await.map_err(db_error)?;
    let manual: BTreeMap<&'static str, Level> = match &saved {
        ScopeChoice::Saved(l) => CATEGORIES
            .iter()
            .filter(|c| !c.required)
            .filter_map(|c| l.get(c.key).map(|v| (c.key, *v)))
            .collect(),
        ScopeChoice::Unset => BTreeMap::new(),
    };
    let needed_by = needs(&state.db).await.map_err(db_error)?;
    let choice = effective(saved, &needed_by);
    let levels: BTreeMap<&'static str, Level> = CATEGORIES
        .iter()
        .map(|c| (c.key, level_of(&choice, c.key)))
        .collect();
    let mut all = scopes_of(&categories_for(&choice));
    // Leaders connecting a corporation wallet or structures ask for more.
    all.push(crate::corp_wallet::SCOPE.to_string());
    all.extend(crate::structures::SCOPES.iter().map(|s| s.to_string()));
    all.sort();
    all.dedup();
    Ok(Json(AdminScopes {
        categories: CATEGORIES.iter().map(CategoryView::from).collect(),
        enabled: CATEGORIES
            .iter()
            .filter(|c| levels.get(c.key) == Some(&Level::Requested))
            .map(|c| c.key)
            .collect(),
        levels,
        manual,
        needed_by,
        requested_scopes: all,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScopesInput {
    /// Requested categories; every other one becomes optional.
    #[serde(default)]
    enabled: Option<Vec<String>>,
    /// Each category's setting. Categories left out, or set to `automatic`, follow what
    /// needs them.
    #[serde(default)]
    levels: Option<BTreeMap<String, Setting>>,
}

/// A category's setting on Admin → Organisation: automatic, or a level set by hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Setting {
    Automatic,
    Off,
    Optional,
    Requested,
}

/// Known, non-required keys set by hand, in catalogue order. Automatic ones are left out.
fn clean_levels(input: &ScopesInput) -> Result<BTreeMap<&'static str, Level>, AdminError> {
    let levels: BTreeMap<String, Setting> = match (&input.levels, &input.enabled) {
        (Some(levels), None) => levels.clone(),
        (None, Some(keys)) => keys
            .iter()
            .map(|k| (k.clone(), Setting::Requested))
            .collect(),
        _ => return Err(bad("Send either levels or enabled")),
    };
    if let Some(unknown) = levels.keys().find(|k| category(k).is_none()) {
        return Err(bad(format!("Unknown category '{unknown}'")));
    }
    Ok(CATEGORIES
        .iter()
        .filter(|c| !c.required)
        .filter_map(|c| match levels.get(c.key) {
            Some(Setting::Automatic) | None => None,
            Some(Setting::Off) => Some((c.key, Level::Off)),
            Some(Setting::Optional) => Some((c.key, Level::Optional)),
            Some(Setting::Requested) => Some((c.key, Level::Requested)),
        })
        .collect())
}

async fn admin_put(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<ScopesInput>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    account
        .require(crate::org::PERMISSION)
        .map_err(|(s, m)| (s, m.to_string()))?;
    crate::mfa::require_step_up(
        &state,
        &account,
        crate::mfa::Level::Any,
        "org.scopes_change",
    )
    .await?;
    let chosen = clean_levels(&input)?;
    let before: BTreeMap<String, Level> = match saved_choice(&state.db).await.map_err(db_error)? {
        ScopeChoice::Saved(l) => l,
        ScopeChoice::Unset => BTreeMap::new(),
    };
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query(
        "INSERT INTO system_config (key, value, updated_at) VALUES ($1, $2, NOW())
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = NOW()",
    )
    .bind(CONFIG_KEY)
    .bind(serde_json::json!(chosen))
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "org.scope_categories_updated",
        "config",
        CONFIG_KEY,
        serde_json::json!({ "from": before, "to": chosen }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// POST /api/v1/characters/{id}/categories/{key}/decline — "not now" on a section card
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeclineInput {
    /// False withdraws an earlier decline.
    declined: bool,
}

/// Records that the pilot declined a category for a character. The decline stands until the
/// pilot changes it, or grants the category.
async fn decline_category(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path((character_id, key)): Path<(i64, String)>,
    Json(input): Json<DeclineInput>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let Some(cat) = category(&key).filter(|c| !c.required) else {
        return Err(bad("Unknown category"));
    };
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let owned: Option<i64> = sqlx::query_scalar(
        "SELECT character_id FROM characters WHERE character_id = $1 AND account_id = $2",
    )
    .bind(character_id)
    .bind(account.account_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    if owned.is_none() {
        return Err(bad("That character isn't on your account"));
    }
    if input.declined {
        sqlx::query(
            "INSERT INTO scope_answers (character_id, category, answer)
             VALUES ($1, $2, 'declined')
             ON CONFLICT (character_id, category) DO NOTHING",
        )
        .bind(character_id)
        .bind(cat.key)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    } else {
        clear_answer(&mut *tx, character_id, cat.key)
            .await
            .map_err(db_error)?;
    }
    audit(
        &mut tx,
        account.account_id,
        ip,
        if input.declined {
            "consent.category_declined"
        } else {
            "consent.category_decline_withdrawn"
        },
        "character",
        character_id,
        serde_json::json!({ "category": cat.key }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Drops a decline (a grant, or the pilot changing their mind).
pub async fn clear_answer<'e, E: sqlx::PgExecutor<'e>>(
    db: E,
    character_id: i64,
    key: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM scope_answers WHERE character_id = $1 AND category = $2")
        .bind(character_id)
        .bind(key)
        .execute(db)
        .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// POST /api/v1/characters/{id}/categories/{key} — a pilot's switch
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct SwitchInput {
    enabled: bool,
}

#[derive(Serialize)]
struct Switched {
    /// Scopes Sovrel may now use for the character.
    granted_scopes: Vec<String>,
    /// Switching on needs one more sign-in with this character: CCP's grant lacks some scopes.
    needs_sign_in: bool,
    /// The categories switched on that need that sign-in, in catalogue order. One EVE sign-in
    /// can ask for all of them (`POST /sso/start` with `grant=a,b`).
    sign_in_categories: Vec<&'static str>,
}

async fn set_category(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path((character_id, key)): Path<(i64, String)>,
    Json(input): Json<SwitchInput>,
) -> Result<Json<Switched>, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let Some(cat) = category(&key) else {
        return Err(bad("Unknown category"));
    };
    switch(&state, &account, ip, character_id, &[cat], input.enabled)
        .await
        .map(Json)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BulkSwitchInput {
    enabled: bool,
    /// The categories to switch. Left out: every category that isn't required or off.
    #[serde(default)]
    categories: Option<Vec<String>>,
}

/// Every switch for a character at once ("Turn all on" / "Turn all off" on Characters).
async fn set_categories(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(character_id): Path<i64>,
    Json(input): Json<BulkSwitchInput>,
) -> Result<Json<Switched>, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let cats: Vec<&'static Category> = match &input.categories {
        Some(keys) => {
            let keys = parse_grant_keys(&keys.join(",")).ok_or_else(|| bad("Unknown category"))?;
            keys.iter().filter_map(|k| category(k)).collect()
        }
        None => {
            let choice = scope_choice(&state.db).await.map_err(db_error)?;
            CATEGORIES
                .iter()
                .filter(|c| grantable(&choice, c.key))
                .collect()
        }
    };
    if cats.is_empty() {
        return Err(bad("Choose at least one category"));
    }
    switch(&state, &account, ip, character_id, &cats, input.enabled)
        .await
        .map(Json)
}

/// Switches categories on or off for one of the account's characters, in one transaction.
async fn switch(
    state: &AppState,
    account: &CurrentAccount,
    ip: Option<std::net::IpAddr>,
    character_id: i64,
    cats: &[&'static Category],
    enabled: bool,
) -> Result<Switched, AdminError> {
    if !enabled && let Some(cat) = cats.iter().find(|c| c.required) {
        return Err(bad(format!(
            "{} can't be switched off: Sovrel needs it to know who you are",
            cat.label
        )));
    }

    let mut tx = state.db.begin().await.map_err(db_error)?;
    let row: Option<Vec<String>> = sqlx::query_scalar(
        "SELECT t.ccp_scopes FROM characters c JOIN esi_tokens t USING (character_id)
         WHERE c.character_id = $1 AND c.account_id = $2
         FOR UPDATE OF t",
    )
    .bind(character_id)
    .bind(account.account_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let Some(ccp_scopes) = row else {
        return Err(bad("That character isn't on your account"));
    };

    for cat in cats {
        if enabled {
            sqlx::query("DELETE FROM scope_restrictions WHERE character_id = $1 AND category = $2")
                .bind(character_id)
                .bind(cat.key)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
            // The live data replaces an HR snapshot.
            crate::hr_snapshot::thaw(&mut tx, character_id, cat.key)
                .await
                .map_err(db_error)?;
        } else {
            sqlx::query(
                "INSERT INTO scope_restrictions (character_id, category, client_ip)
                 VALUES ($1, $2, $3::inet) ON CONFLICT DO NOTHING",
            )
            .bind(character_id)
            .bind(cat.key)
            .bind(ip.map(|i| i.to_string()))
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            // A pilot who applied leaves leaders a snapshot of it (docs/design/recruitment.md).
            if crate::hr_snapshot::freeze(
                &mut tx,
                account.account_id,
                character_id,
                cat.key,
                &crate::pilot::category_sections(cat.key),
            )
            .await
            .map_err(db_error)?
            {
                audit(
                    &mut tx,
                    account.account_id,
                    ip,
                    "hr.snapshot_frozen",
                    "character",
                    character_id,
                    serde_json::json!({ "category": cat.key }),
                )
                .await?;
            }
            // What was read with it goes at once, not at the next sweep.
            crate::pilot::forget_category(&mut *tx, character_id, cat.key)
                .await
                .map_err(db_error)?;
        }
    }
    let restricted = restricted_categories(&mut *tx, character_id)
        .await
        .map_err(db_error)?;
    let granted = usable(&ccp_scopes, &restricted);
    sqlx::query(
        "UPDATE esi_tokens SET granted_scopes = $2, updated_at = NOW() WHERE character_id = $1",
    )
    .bind(character_id)
    .bind(&granted)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    for cat in cats {
        audit(
            &mut tx,
            account.account_id,
            ip,
            if enabled {
                "consent.category_allowed"
            } else {
                "consent.category_restricted"
            },
            "character",
            character_id,
            serde_json::json!({ "category": cat.key, "scopes": cat.scopes }),
        )
        .await?;
    }
    tx.commit().await.map_err(db_error)?;

    // Drop the cached access token, then re-check the State (a State may require the scopes).
    state.token_cache.forget(character_id);
    crate::state_engine::evaluate_account_state(&state.db, account.account_id, ip)
        .await
        .map_err(db_error)?;

    let sign_in_categories: Vec<&'static str> = if enabled {
        cats.iter()
            .filter(|c| !category_granted(c.key, &ccp_scopes))
            .map(|c| c.key)
            .collect()
    } else {
        Vec::new()
    };
    Ok(Switched {
        granted_scopes: granted,
        needs_sign_in: !sign_in_categories.is_empty(),
        sign_in_categories,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scope_is_in_one_category() {
        let mut seen = BTreeSet::new();
        for c in CATEGORIES {
            for s in c.scopes {
                assert!(seen.insert(*s), "{s} is in two categories");
            }
        }
        assert!(CATEGORIES.iter().filter(|c| c.required).count() >= 1);
        // Sensitive categories match the scopes CCP's policy treats as private.
        for c in CATEGORIES {
            for s in c.scopes {
                assert_eq!(crate::sso::is_sensitive_scope(s), c.sensitive, "{s}");
            }
        }
    }

    #[test]
    fn restricted_categories_leave_the_usable_set() {
        let ccp: Vec<String> = [
            "publicData",
            "esi-wallet.read_character_wallet.v1",
            "esi-skills.read_skills.v1",
            "esi-skills.read_skills.v1",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            usable(&ccp, &["wallet".into()]),
            vec!["esi-skills.read_skills.v1", "publicData"]
        );
        assert_eq!(usable(&ccp, &["nonsense".into()]).len(), 3);
        let with_structures = [
            "publicData",
            "esi-skills.read_skills.v1",
            STRUCTURE_NAMES_SCOPE,
        ]
        .map(String::from)
        .to_vec();
        let switched_off = usable(&with_structures, &["skills".into()]);
        assert!(switched_off.iter().any(|s| s == "publicData"));
        assert!(!switched_off.iter().any(|s| s == STRUCTURE_NAMES_SCOPE));
        assert!(
            usable(&with_structures, &[])
                .iter()
                .any(|s| s == STRUCTURE_NAMES_SCOPE)
        );
    }

    fn scope_param(scopes: &[String]) -> String {
        let url = crate::sso::eve_authorize_url(
            "client",
            "http://localhost/sso/callback",
            &scopes.join(" "),
            "chal",
            "st",
        );
        url::Url::parse(&url)
            .unwrap()
            .query_pairs()
            .find(|(k, _)| k == "scope")
            .unwrap()
            .1
            .into_owned()
    }

    #[test]
    fn sign_in_asks_only_for_the_identity_category() {
        let identity = "esi-characters.read_corporation_roles.v1 publicData";
        for choice in [
            ScopeChoice::Unset,
            parse_scope_choice(Some(&serde_json::json!(["mail", "skills", "wallet"]))),
            parse_scope_choice(Some(&serde_json::json!({"mail": "requested"}))),
        ] {
            assert_eq!(scope_param(&sign_in_scope_list(&choice, false)), identity);
        }
    }

    #[test]
    fn levels_read_both_formats() {
        let unset = ScopeChoice::Unset;
        assert_eq!(level_of(&unset, "mail"), Level::Optional);
        assert_eq!(level_of(&unset, "core"), Level::Requested);

        // The format before levels: listed categories are requested, the rest optional.
        let old = parse_scope_choice(Some(&serde_json::json!(["mail"])));
        assert_eq!(level_of(&old, "mail"), Level::Requested);
        assert_eq!(level_of(&old, "wallet"), Level::Optional);

        let new = parse_scope_choice(Some(
            &serde_json::json!({"mail": "off", "wallet": "requested"}),
        ));
        assert_eq!(level_of(&new, "mail"), Level::Off);
        assert_eq!(level_of(&new, "wallet"), Level::Requested);
        assert_eq!(level_of(&new, "skills"), Level::Optional);
        // The required category can't be turned off.
        let core_off = parse_scope_choice(Some(&serde_json::json!({"core": "off"})));
        assert_eq!(level_of(&core_off, "core"), Level::Requested);

        let garbage = parse_scope_choice(Some(&serde_json::json!({"all": true})));
        assert_eq!(garbage, ScopeChoice::Unset);
    }

    #[test]
    fn hr_asks_for_every_category_that_isnt_off() {
        assert_eq!(sign_in_scope_list(&ScopeChoice::Unset, true), all_scopes());
        let mail_off = parse_scope_choice(Some(&serde_json::json!({"mail": "off"})));
        let hr = scope_param(&sign_in_scope_list(&mail_off, true));
        assert!(!hr.contains("esi-mail"), "{hr}");
        for scope in [
            "publicData",
            "esi-wallet.read_character_wallet.v1",
            "esi-assets.read_assets.v1",
            STRUCTURE_NAMES_SCOPE,
        ] {
            assert!(hr.split_whitespace().any(|s| s == scope), "{hr}");
        }
    }

    #[test]
    fn a_grant_keeps_what_the_character_has_and_adds_the_category() {
        let now: Vec<String> = [
            "publicData",
            "esi-characters.read_corporation_roles.v1",
            "esi-wallet.read_character_wallet.v1",
            crate::corp_wallet::SCOPE,
        ]
        .map(String::from)
        .to_vec();
        let asked = grant_scope_list(&now, &["skills"]);
        for scope in now.iter().map(String::as_str).chain([
            "esi-skills.read_skills.v1",
            "esi-clones.read_implants.v1",
            STRUCTURE_NAMES_SCOPE,
        ]) {
            assert!(asked.iter().any(|s| s == scope), "{scope}");
        }
        assert!(!asked.iter().any(|s| s.contains("esi-mail")));
        // A character with no working token still asks for the identity category.
        let fresh = grant_scope_list(&[], &["mail"]);
        assert!(fresh.iter().any(|s| s == "publicData"));
        assert!(fresh.iter().any(|s| s == "esi-mail.read_mail.v1"));

        assert!(category_granted("skills", &asked));
        assert!(!category_granted("mail", &asked));
    }

    #[test]
    fn one_grant_asks_for_every_chosen_category() {
        let now: Vec<String> = ["publicData", "esi-characters.read_corporation_roles.v1"]
            .map(String::from)
            .to_vec();
        let asked = grant_scope_list(&now, &["skills", "wallet", "mail"]);
        for key in ["core", "skills", "wallet", "mail"] {
            assert!(category_granted(key, &asked), "{key}");
        }
        assert!(asked.iter().any(|s| s == STRUCTURE_NAMES_SCOPE));
        assert!(!category_granted("assets", &asked));
        // Sorted and without repeats: it goes straight into CCP's scope parameter.
        let mut sorted = asked.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(asked, sorted);
        let param = scope_param(&asked);
        assert!(
            param.contains("esi-wallet.read_character_wallet.v1"),
            "{param}"
        );
        assert!(param.contains("esi-mail.read_mail.v1"), "{param}");
    }

    #[test]
    fn grant_keys_are_a_comma_list_of_grantable_categories() {
        assert_eq!(parse_grant_keys("skills"), Some(vec!["skills"]));
        // Catalogue order, each once, spaces ignored.
        assert_eq!(
            parse_grant_keys(" mail,skills , mail,,wallet"),
            Some(vec!["skills", "wallet", "mail"])
        );
        assert_eq!(parse_grant_keys(""), None);
        assert_eq!(parse_grant_keys(" , "), None);
        assert_eq!(parse_grant_keys("skills,bogus"), None);

        let choice = parse_scope_choice(Some(&serde_json::json!({"mail": "off"})));
        assert_eq!(
            grant_keys(&choice, "skills,wallet"),
            Some(vec!["skills", "wallet"])
        );
        // One key the pilot may not share refuses the whole grant.
        assert_eq!(grant_keys(&choice, "skills,mail"), None);
        assert_eq!(grant_keys(&choice, "core,skills"), None);
    }

    #[test]
    fn only_optional_or_requested_categories_can_be_granted() {
        let choice = parse_scope_choice(Some(
            &serde_json::json!({"mail": "off", "wallet": "requested"}),
        ));
        assert!(!grantable(&choice, "mail"));
        assert!(grantable(&choice, "wallet"));
        assert!(grantable(&choice, "skills"));
        assert!(!grantable(&choice, "core"));
        assert!(!grantable(&choice, "bogus"));
    }

    #[tokio::test]
    async fn sign_in_asks_for_identity_whatever_is_saved() {
        let url = match std::env::var("DATABASE_URL") {
            Ok(url) => url,
            Err(_) => {
                eprintln!("DATABASE_URL not set; skipping");
                return;
            }
        };
        let _lock = crate::exclusive_db_test(&url).await;
        let db = PgPool::connect(&url).await.expect("connect");
        sqlx::migrate!("../../migrations")
            .run(&db)
            .await
            .expect("migrate");
        let previous: Option<serde_json::Value> =
            sqlx::query_scalar("SELECT value FROM system_config WHERE key = $1")
                .bind(CONFIG_KEY)
                .fetch_optional(&db)
                .await
                .unwrap();
        sqlx::query("DELETE FROM system_config WHERE key = $1")
            .bind(CONFIG_KEY)
            .execute(&db)
            .await
            .unwrap();

        let identity = "esi-characters.read_corporation_roles.v1 publicData";
        let fresh = sign_in_scopes(&db, false).await.unwrap();
        assert_eq!(scope_param(&fresh), identity);

        sqlx::query("INSERT INTO system_config (key, value) VALUES ($1, $2)")
            .bind(CONFIG_KEY)
            .bind(serde_json::json!({"mail": "requested", "wallet": "off"}))
            .execute(&db)
            .await
            .unwrap();
        let saved = sign_in_scopes(&db, false).await.unwrap();
        assert_eq!(scope_param(&saved), identity);

        let hr = sign_in_scopes(&db, true).await.unwrap();
        assert!(!hr.iter().any(|s| s.contains("wallet")));
        assert!(hr.iter().any(|s| s.contains("esi-mail")));
        assert!(hr.iter().any(|s| s.contains("esi-assets")));
        assert!(enabled_categories(&db).await.unwrap().contains(&"mail"));
        assert!(!enabled_categories(&db).await.unwrap().contains(&"wallet"));

        match previous {
            None => {
                sqlx::query("DELETE FROM system_config WHERE key = $1")
                    .bind(CONFIG_KEY)
                    .execute(&db)
                    .await
                    .unwrap();
            }
            Some(value) => {
                sqlx::query(
                    "INSERT INTO system_config (key, value) VALUES ($1, $2)
                     ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value",
                )
                .bind(CONFIG_KEY)
                .bind(value)
                .execute(&db)
                .await
                .unwrap();
            }
        }
    }

    #[test]
    fn admins_set_levels_for_known_optional_categories() {
        let from_list = clean_levels(&ScopesInput {
            enabled: Some(vec!["mail".into(), "core".into(), "skills".into()]),
            levels: None,
        })
        .unwrap();
        assert_eq!(
            from_list.into_iter().collect::<Vec<_>>(),
            vec![("mail", Level::Requested), ("skills", Level::Requested)]
        );
        let from_map = clean_levels(&ScopesInput {
            enabled: None,
            levels: Some(
                [
                    ("wallet".to_string(), Setting::Off),
                    ("mail".to_string(), Setting::Optional),
                    ("skills".to_string(), Setting::Automatic),
                    ("core".to_string(), Setting::Off),
                ]
                .into(),
            ),
        })
        .unwrap();
        // Optional set by hand is kept; automatic is left out.
        assert_eq!(
            from_map.into_iter().collect::<Vec<_>>(),
            vec![("mail", Level::Optional), ("wallet", Level::Off)]
        );
        assert!(
            clean_levels(&ScopesInput {
                enabled: Some(vec!["bogus".into()]),
                levels: None
            })
            .is_err()
        );
        assert!(
            clean_levels(&ScopesInput {
                enabled: None,
                levels: None
            })
            .is_err()
        );
    }

    #[test]
    fn automatic_categories_follow_what_needs_them() {
        let needed: BTreeMap<&'static str, Vec<String>> = [
            ("fleets", vec!["Fleets and PAPs module".to_string()]),
            ("location", vec!["Wormies app".to_string()]),
        ]
        .into();
        let saved = ScopeChoice::Saved(
            [
                ("location".to_string(), Level::Off),
                ("mail".to_string(), Level::Requested),
            ]
            .into(),
        );
        let eff = effective(saved, &needed);
        assert_eq!(level_of(&eff, "fleets"), Level::Requested);
        // Set by hand wins over what needs it.
        assert_eq!(level_of(&eff, "location"), Level::Off);
        assert_eq!(level_of(&eff, "mail"), Level::Requested);
        assert_eq!(level_of(&eff, "wallet"), Level::Optional);
        assert_eq!(
            effective(ScopeChoice::Unset, &BTreeMap::new()),
            ScopeChoice::Unset
        );
    }
}
