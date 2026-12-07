// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Automatic tokens: ESI scopes grouped into plain-language categories (migration 0011,
//! docs/design/coalition-structure.md → Tokens).
//!
//! - **The org decides what to ask for.** Leadership picks the categories on Admin →
//!   Organisation (`system_config` key `org.scope_categories`). A sign-in asks CCP for those
//!   scopes, after one disclosure screen (`POST /sso/start`). Until a list is saved, sign-in
//!   asks for `publicData` only. An HR application (`hr=1`) asks for every category.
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
use std::collections::BTreeSet;

pub const CONFIG_KEY: &str = "org.scope_categories";

/// Names of player structures the character can dock at. Requested with Skills & clones,
/// but a token may omit it: skills and clones still load, and the page asks the pilot to grant it.
pub const STRUCTURE_NAMES_SCOPE: &str = "esi-universe.read_structures.v1";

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
];

pub fn category(key: &str) -> Option<&'static Category> {
    CATEGORIES.iter().find(|c| c.key == key)
}

/// What is stored under `org.scope_categories`.
#[derive(Debug, PartialEq)]
pub enum ScopeChoice {
    /// No row, or a value that is not a list. Fail closed: do not ask for every category.
    Unset,
    /// An admin saved a list, which may be empty.
    Saved(Vec<String>),
}

/// A missing or unreadable list is unset. A saved list, including `[]`, is saved.
pub fn parse_scope_choice(value: Option<&serde_json::Value>) -> ScopeChoice {
    match value {
        None => ScopeChoice::Unset,
        Some(v) => match serde_json::from_value::<Vec<String>>(v.clone()) {
            Ok(keys) => ScopeChoice::Saved(keys),
            Err(_) => ScopeChoice::Unset,
        },
    }
}

pub async fn scope_choice(db: &PgPool) -> Result<ScopeChoice, sqlx::Error> {
    let stored: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM system_config WHERE key = $1")
            .bind(CONFIG_KEY)
            .fetch_optional(db)
            .await?;
    Ok(parse_scope_choice(stored.as_ref()))
}

/// Categories the org has turned on. Required categories are included only after an admin
/// has saved a list. Until then the list is empty: sign-in asks for `publicData` alone.
pub async fn enabled_categories(db: &PgPool) -> Result<Vec<&'static str>, sqlx::Error> {
    Ok(categories_for(&scope_choice(db).await?))
}

fn categories_for(choice: &ScopeChoice) -> Vec<&'static str> {
    match choice {
        ScopeChoice::Unset => Vec::new(),
        ScopeChoice::Saved(keys) => CATEGORIES
            .iter()
            .filter(|c| c.required || keys.iter().any(|k| k == c.key))
            .map(|c| c.key)
            .collect(),
    }
}

fn scopes_of(keys: &[&str]) -> Vec<String> {
    let mut out = BTreeSet::new();
    for key in keys {
        if let Some(c) = category(key) {
            out.extend(c.scopes.iter().map(|s| (*s).to_string()));
        }
    }
    // Structure names ride along with skills. They are not in that category's required
    // list: an older token without them still shows skills and clones.
    if keys.contains(&"skills") {
        out.insert(STRUCTURE_NAMES_SCOPE.to_string());
    }
    out.into_iter().collect()
}

/// Every scope in the catalogue, for an HR application. Sorted.
pub fn all_scopes() -> Vec<String> {
    let mut out = BTreeSet::new();
    for c in CATEGORIES {
        out.extend(c.scopes.iter().map(|s| (*s).to_string()));
    }
    out.insert(STRUCTURE_NAMES_SCOPE.to_string());
    out.into_iter().collect()
}

/// Scopes of the categories an admin has saved, including the required ones.
/// An unset list contributes nothing here; sign-in adds `publicData` itself.
pub async fn enabled_scopes(db: &PgPool) -> Result<Vec<String>, sqlx::Error> {
    let keys = categories_for(&scope_choice(db).await?);
    Ok(scopes_of(&keys))
}

/// What a sign-in asks CCP for.
///
/// - No saved list: `publicData` only.
/// - A saved list: the required category plus the categories in the list.
/// - `hr_apply`: every category. Applying through HR is the one path that asks for all of them.
pub fn sign_in_scope_list(choice: &ScopeChoice, hr_apply: bool) -> Vec<String> {
    if hr_apply {
        return all_scopes();
    }
    match choice {
        ScopeChoice::Unset => vec!["publicData".to_string()],
        ScopeChoice::Saved(_) => scopes_of(&categories_for(choice)),
    }
}

pub async fn sign_in_scopes(db: &PgPool, hr_apply: bool) -> Result<Vec<String>, sqlx::Error> {
    Ok(sign_in_scope_list(&scope_choice(db).await?, hr_apply))
}

/// What an ordinary sign-in asks CCP for (not an HR application).
pub async fn requested_scopes(db: &PgPool) -> Result<Vec<String>, sqlx::Error> {
    sign_in_scopes(db, false).await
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
        .route("/characters/{id}/categories/{key}", post(set_category))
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
    /// Categories every sign-in asks for. Empty until an admin saves a list: the request
    /// is then `publicData` only.
    categories: Vec<CategoryView>,
    /// True when no list is saved. The screen must not imply that mail, wallet, or the
    /// other categories are being requested.
    requests_only_public_data: bool,
    /// Not an ESI scope: what the background checks do with data the pilot shares.
    vetting: VettingNotice,
    /// How long background-check findings are kept after they were last seen (Thresholds).
    report_retention_days: i64,
}

#[derive(Deserialize)]
struct DisclosureQuery {
    /// `hr` is the application flow. It shows every category and sets a short-lived cookie
    /// that `POST /sso/start` requires before it will ask CCP for all of them.
    flow: Option<String>,
}

async fn disclosure(
    State(state): State<AppState>,
    Query(q): Query<DisclosureQuery>,
) -> Result<(HeaderMap, Json<Disclosure>), AdminError> {
    let hr = q.flow.as_deref() == Some("hr");
    let db = &state.db;
    let choice = scope_choice(db).await.map_err(db_error)?;
    let enabled = if hr {
        CATEGORIES.iter().map(|c| c.key).collect()
    } else {
        categories_for(&choice)
    };
    let categories: Vec<CategoryView> = enabled
        .iter()
        .filter_map(|k| category(k))
        .map(CategoryView::from)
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
            requests_only_public_data: !hr && matches!(choice, ScopeChoice::Unset),
            vetting: VETTING,
            report_retention_days,
        }),
    ))
}

// ---------------------------------------------------------------------------
// Admin: which categories the org asks for
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct AdminScopes {
    categories: Vec<CategoryView>,
    enabled: Vec<&'static str>,
    /// Every scope sign-ins ask for now, plus the corporation wallet one; the EVE application
    /// must allow all of them.
    requested_scopes: Vec<String>,
}

async fn admin_get(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<AdminScopes>, AdminError> {
    account
        .require(crate::org::PERMISSION)
        .map_err(|(s, m)| (s, m.to_string()))?;
    Ok(Json(AdminScopes {
        categories: CATEGORIES.iter().map(CategoryView::from).collect(),
        enabled: enabled_categories(&state.db).await.map_err(db_error)?,
        requested_scopes: {
            // Leaders connecting a corporation wallet ask for one more.
            let mut all = requested_scopes(&state.db).await.map_err(db_error)?;
            all.push(crate::corp_wallet::SCOPE.to_string());
            all.sort();
            all
        },
    }))
}

#[derive(Deserialize)]
struct ScopesInput {
    enabled: Vec<String>,
}

/// Known, non-required keys in catalogue order.
fn clean_selection(keys: &[String]) -> Result<Vec<&'static str>, AdminError> {
    if let Some(unknown) = keys.iter().find(|k| category(k).is_none()) {
        return Err(bad(format!("Unknown category '{unknown}'")));
    }
    Ok(CATEGORIES
        .iter()
        .filter(|c| !c.required && keys.iter().any(|k| k == c.key))
        .map(|c| c.key)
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
    let chosen = clean_selection(&input.enabled)?;
    let before = enabled_categories(&state.db).await.map_err(db_error)?;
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
    if cat.required && !input.enabled {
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

    if input.enabled {
        sqlx::query("DELETE FROM scope_restrictions WHERE character_id = $1 AND category = $2")
            .bind(character_id)
            .bind(cat.key)
            .execute(&mut *tx)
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
        // What was read with it goes at once, not at the next sweep.
        crate::pilot::forget_category(&mut *tx, character_id, cat.key)
            .await
            .map_err(db_error)?;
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
    audit(
        &mut tx,
        account.account_id,
        ip,
        if input.enabled {
            "consent.category_allowed"
        } else {
            "consent.category_restricted"
        },
        "character",
        character_id,
        serde_json::json!({ "category": cat.key, "scopes": cat.scopes }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;

    // Drop the cached access token, then re-check the State (a State may require the scopes).
    state.token_cache.forget(character_id);
    crate::state_engine::evaluate_account_state(&state.db, account.account_id, ip)
        .await
        .map_err(db_error)?;

    let needs_sign_in = input.enabled
        && cat
            .scopes
            .iter()
            .any(|s| !ccp_scopes.iter().any(|g| g == s));
    Ok(Json(Switched {
        granted_scopes: granted,
        needs_sign_in,
    }))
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

    #[test]
    fn unset_or_unreadable_list_asks_only_for_public_data() {
        let url = |scopes: &[String]| {
            crate::sso::eve_authorize_url(
                "client",
                "http://localhost/sso/callback",
                &scopes.join(" "),
                "chal",
                "st",
            )
        };
        let scope_of = |url: &str| {
            url::Url::parse(url)
                .unwrap()
                .query_pairs()
                .find(|(k, _)| k == "scope")
                .unwrap()
                .1
                .into_owned()
        };

        let fresh = sign_in_scope_list(&ScopeChoice::Unset, false);
        assert_eq!(scope_of(&url(&fresh)), "publicData");
        assert!(!scope_of(&url(&fresh)).contains("esi-"));

        let garbage = parse_scope_choice(Some(&serde_json::json!({"all": true})));
        assert_eq!(garbage, ScopeChoice::Unset);
        assert_eq!(
            scope_of(&url(&sign_in_scope_list(&garbage, false))),
            "publicData"
        );

        let saved = ScopeChoice::Saved(vec!["mail".into(), "skills".into()]);
        let saved_scopes = sign_in_scope_list(&saved, false);
        let saved_param = scope_of(&url(&saved_scopes));
        for scope in [
            "publicData",
            "esi-characters.read_corporation_roles.v1",
            "esi-mail.read_mail.v1",
            "esi-skills.read_skills.v1",
        ] {
            assert!(
                saved_param.split_whitespace().any(|s| s == scope),
                "{saved_param}"
            );
        }
        assert!(!saved_param.contains("esi-wallet"));
        assert!(!saved_param.contains("esi-location"));
        assert!(
            saved_param
                .split_whitespace()
                .any(|s| s == STRUCTURE_NAMES_SCOPE),
            "{saved_param}"
        );
        let mail_only = sign_in_scope_list(&ScopeChoice::Saved(vec!["mail".into()]), false);
        assert!(!mail_only.iter().any(|s| s == STRUCTURE_NAMES_SCOPE));

        let hr = sign_in_scope_list(&ScopeChoice::Unset, true);
        let hr_param = scope_of(&url(&hr));
        for scope in [
            "publicData",
            "esi-mail.read_mail.v1",
            "esi-wallet.read_character_wallet.v1",
            "esi-assets.read_assets.v1",
            "esi-location.read_location.v1",
        ] {
            assert!(
                hr_param.split_whitespace().any(|s| s == scope),
                "{hr_param}"
            );
        }
        assert_eq!(hr, all_scopes());
    }

    #[tokio::test]
    async fn fresh_database_authorize_url_is_public_data_until_a_list_is_saved() {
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

        let fresh = sign_in_scopes(&db, false).await.unwrap();
        let fresh_url = crate::sso::eve_authorize_url(
            "client",
            "http://localhost/sso/callback",
            &fresh.join(" "),
            "chal",
            "st",
        );
        let fresh_scope = url::Url::parse(&fresh_url)
            .unwrap()
            .query_pairs()
            .find(|(k, _)| k == "scope")
            .unwrap()
            .1
            .into_owned();
        assert_eq!(fresh_scope, "publicData");

        sqlx::query("INSERT INTO system_config (key, value) VALUES ($1, $2)")
            .bind(CONFIG_KEY)
            .bind(serde_json::json!(["mail", "skills"]))
            .execute(&db)
            .await
            .unwrap();
        let saved = sign_in_scopes(&db, false).await.unwrap();
        assert!(saved.iter().any(|s| s == "esi-mail.read_mail.v1"));
        assert!(saved.iter().any(|s| s == "publicData"));
        assert!(!saved.iter().any(|s| s.contains("wallet")));

        let hr = sign_in_scopes(&db, true).await.unwrap();
        assert!(hr.iter().any(|s| s.contains("wallet")));
        assert!(hr.iter().any(|s| s.contains("esi-mail")));
        assert!(hr.iter().any(|s| s.contains("esi-assets")));
        assert_eq!(hr, all_scopes());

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
    fn admins_pick_known_optional_categories() {
        assert_eq!(
            clean_selection(&["mail".into(), "core".into(), "skills".into()]).unwrap(),
            vec!["skills", "mail"]
        );
        assert!(clean_selection(&["bogus".into()]).is_err());
    }
}
