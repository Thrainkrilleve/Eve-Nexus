// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! What an add-on may read from Sovrel, and its Discord posts (`sovrel:addon/org`).
//!
//! Each call is checked against the package's `[sovrel]` table, which the admin approved at
//! install:
//!
//! - **`members`** opens the member list, groups, States and any member's characters. Members
//!   are active accounts outside the default (Guest) State. Without it an add-on sees only the
//!   characters of the pilot calling it.
//! - **`esi_categories`** lets it borrow tokens like an app does (`oidc/esi_loan.rs`): only for
//!   pilots who agreed on the add-on's consent screen, only the categories they agreed to that
//!   the character shares now, narrowed at CCP, never a refresh token. Every loan fetched from
//!   CCP is written to `esi_token_loans` and the audit log.
//! - **`discord`** lets it post to the one webhook an admin set for it, mentions off, as the
//!   add-on's name, 30 posts a minute. Each post is audited.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::package::Reads;
use super::runtime::{OrgCharacter, OrgEsiToken, OrgMember, OrgNamed, OrgSlugged};
use crate::{
    AppState,
    admin::{AdminError, audit, bad, db_error, not_found},
    client_ip::ClientIp,
    oidc::esi_loan,
    reporter::alerts::{post_as, valid_webhook},
    scopes,
    session::{self, CurrentAccount},
    tokens,
};

/// Discord posts per add-on per minute.
pub const POSTS_PER_MINUTE: u32 = 30;
const MAX_POST: usize = 2000;
/// Members returned at most; a bigger organisation gets the first this many by account.
const MAX_MEMBERS: i64 = 20_000;

/// The add-on making a call, and the pilot it is answering (none in a job).
pub struct Who {
    pub addon_id: Uuid,
    pub slug: String,
    pub name: String,
    pub reads: Reads,
    pub caller: Option<Uuid>,
}

fn unavailable(_: sqlx::Error) -> String {
    "Sovrel's data isn't available right now".into()
}

fn need_members(who: &Who) -> Result<(), String> {
    if who.reads.members {
        Ok(())
    } else {
        Err("This add-on didn't ask to read members ([sovrel] members = true)".into())
    }
}

/// Active and outside the default (Guest) State.
async fn is_member(state: &AppState, account: Uuid) -> Result<bool, String> {
    sqlx::query_scalar(
        "SELECT a.is_active AND a.state_id IS NOT NULL AND NOT COALESCE(st.is_default, TRUE)
         FROM accounts a LEFT JOIN states st ON st.id = a.state_id WHERE a.id = $1",
    )
    .bind(account)
    .fetch_optional(&state.db)
    .await
    .map(|m: Option<bool>| m.unwrap_or(false))
    .map_err(unavailable)
}

fn character(c: crate::oidc::read_api::Character) -> OrgCharacter {
    OrgCharacter {
        character_id: c.character_id,
        name: c.name,
        is_main: c.is_main,
        corporation: c.corporation.map(|n| OrgNamed {
            id: n.id,
            name: n.name,
        }),
        alliance: c.alliance.map(|n| OrgNamed {
            id: n.id,
            name: n.name,
        }),
    }
}

pub async fn characters(
    state: &AppState,
    who: &Who,
    account: &str,
) -> Result<Vec<OrgCharacter>, String> {
    let account: Uuid = account
        .parse()
        .map_err(|_| format!("'{account}' isn't an account id"))?;
    if who.caller != Some(account) {
        need_members(who)?;
        if !is_member(state, account).await? {
            return Err("No such member".into());
        }
    }
    let rows = crate::oidc::read_api::load_characters(&state.db, account, false)
        .await
        .map_err(unavailable)?;
    Ok(rows.into_iter().map(character).collect())
}

#[derive(sqlx::FromRow)]
struct MemberRow {
    account_id: Uuid,
    state: Option<String>,
    groups: Vec<String>,
    character_id: Option<i64>,
    character_name: Option<String>,
    corporation_id: Option<i64>,
    corporation_name: Option<String>,
    alliance_id: Option<i64>,
    alliance_name: Option<String>,
}

pub async fn members(state: &AppState, who: &Who) -> Result<Vec<OrgMember>, String> {
    need_members(who)?;
    let rows: Vec<MemberRow> = sqlx::query_as(
        "SELECT a.id AS account_id, st.slug AS state,
                ARRAY(SELECT g.slug FROM group_memberships m JOIN groups g ON g.id = m.group_id
                      WHERE m.account_id = a.id ORDER BY g.slug) AS groups,
                c.character_id, c.character_name,
                c.corporation_id, corp.name AS corporation_name,
                c.alliance_id, ally.name AS alliance_name
         FROM accounts a
         JOIN states st ON st.id = a.state_id AND NOT st.is_default
         LEFT JOIN characters c ON c.account_id = a.id AND c.is_main
         LEFT JOIN eve_entity_names corp ON corp.id = c.corporation_id AND corp.category = 'corporation'
         LEFT JOIN eve_entity_names ally ON ally.id = c.alliance_id AND ally.category = 'alliance'
         WHERE a.is_active
         ORDER BY a.id LIMIT $1",
    )
    .bind(MAX_MEMBERS)
    .fetch_all(&state.db)
    .await
    .map_err(unavailable)?;
    Ok(rows
        .into_iter()
        .map(|r| OrgMember {
            account_id: r.account_id.to_string(),
            main: r.character_id.map(|id| OrgCharacter {
                character_id: id,
                name: r.character_name.unwrap_or_default(),
                is_main: true,
                corporation: r.corporation_id.map(|id| OrgNamed {
                    id,
                    name: r.corporation_name,
                }),
                alliance: r.alliance_id.map(|id| OrgNamed {
                    id,
                    name: r.alliance_name,
                }),
            }),
            state: r.state,
            groups: r.groups,
        })
        .collect())
}

pub async fn groups(state: &AppState, who: &Who) -> Result<Vec<OrgSlugged>, String> {
    need_members(who)?;
    slugged(state, "SELECT slug, name FROM groups ORDER BY slug").await
}

pub async fn states(state: &AppState, who: &Who) -> Result<Vec<OrgSlugged>, String> {
    need_members(who)?;
    slugged(state, "SELECT slug, name FROM states ORDER BY slug").await
}

async fn slugged(state: &AppState, sql: &'static str) -> Result<Vec<OrgSlugged>, String> {
    let rows: Vec<(String, String)> = sqlx::query_as(sql)
        .fetch_all(&state.db)
        .await
        .map_err(unavailable)?;
    Ok(rows
        .into_iter()
        .map(|(slug, name)| OrgSlugged { slug, name })
        .collect())
}

/// Any refusal about the character is this one message, so an add-on can't probe whose
/// characters exist or who agreed.
const NO_TOKEN: &str = "No ESI token can be lent for this character";

pub async fn esi_token(
    state: &AppState,
    who: &Who,
    character_id: i64,
) -> Result<OrgEsiToken, String> {
    if who.reads.esi_categories.is_empty() {
        return Err("This add-on didn't ask to borrow ESI ([sovrel] esi_categories)".into());
    }
    let holder: Option<(Uuid, Vec<String>, String)> = sqlx::query_as(
        "SELECT c.account_id, t.granted_scopes, t.status::text
         FROM characters c JOIN esi_tokens t USING (character_id)
         WHERE c.character_id = $1",
    )
    .bind(character_id)
    .fetch_optional(&state.db)
    .await
    .map_err(unavailable)?;
    let Some((account, granted, status)) = holder else {
        return Err(NO_TOKEN.into());
    };
    if status != "valid" || !is_member(state, account).await? {
        return Err(NO_TOKEN.into());
    }
    let agreed: Option<Vec<String>> = sqlx::query_scalar(
        "SELECT esi_categories FROM addon_consents WHERE addon_id = $1 AND account_id = $2",
    )
    .bind(who.addon_id)
    .bind(account)
    .fetch_optional(&state.db)
    .await
    .map_err(unavailable)?;
    let Some(agreed) = agreed else {
        return Err(NO_TOKEN.into());
    };
    let restricted = scopes::restricted_categories(&state.db, character_id)
        .await
        .map_err(unavailable)?;
    let categories = esi_loan::lendable(&who.reads.esi_categories, &agreed, &restricted, &granted);
    let wanted = esi_loan::loan_scopes(&categories, &granted);
    if wanted.is_empty() {
        return Err(NO_TOKEN.into());
    }
    let answer = |token: String, left: u64| OrgEsiToken {
        access_token: token,
        expires_in: u32::try_from(left).unwrap_or(u32::MAX),
        scopes: wanted.clone(),
        character_id,
    };
    if let Some((token, left)) = state
        .esi_loan_cache
        .get(who.addon_id, character_id, &wanted)
    {
        return Ok(answer(token, left));
    }
    let (token, lent, exp) = match tokens::narrowed_access_token(state, character_id, &wanted).await
    {
        Ok(t) => t,
        Err(tokens::RefreshError::Transient(_)) => {
            return Err("EVE SSO couldn't be reached; try again later".into());
        }
        Err(_) => return Err(NO_TOKEN.into()),
    };
    if !lent.is_empty() && lent.iter().any(|s| !wanted.contains(s)) {
        tracing::error!(
            character_id,
            "EVE SSO returned more scopes than asked for; the add-on loan was refused"
        );
        return Err(NO_TOKEN.into());
    }
    let categories: Vec<String> = categories.iter().map(|c| (*c).to_string()).collect();
    let recorded = async {
        let mut tx = state.db.begin().await?;
        sqlx::query(
            "INSERT INTO esi_token_loans (addon_id, account_id, character_id, categories)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(who.addon_id)
        .bind(account)
        .bind(character_id)
        .bind(&categories)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO audit_logs (actor_account_id, action, target_type, target_id, metadata)
             VALUES (NULL, 'esi.token_lent', 'character', $1, $2)",
        )
        .bind(character_id.to_string())
        .bind(json!({
            "addon": who.slug,
            "account_id": account,
            "categories": categories,
        }))
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    }
    .await;
    // A loan that can't be recorded isn't handed out.
    recorded.map_err(unavailable)?;
    // Cached only once recorded, so a cache hit is always a recorded loan.
    state
        .esi_loan_cache
        .put(who.addon_id, character_id, &token.token, &wanted, exp);
    let left = (exp - chrono::Utc::now().timestamp()).max(0) as u64;
    Ok(answer(token.token.as_str().to_string(), left))
}

/// Takes one post from the add-on's allowance for this minute.
fn take_post(addon: Uuid) -> bool {
    static POSTS: OnceLock<Mutex<HashMap<Uuid, (Instant, u32)>>> = OnceLock::new();
    let mut posts = POSTS
        .get_or_init(Mutex::default)
        .lock()
        .expect("post count lock");
    let now = Instant::now();
    let entry = posts.entry(addon).or_insert((now, 0));
    if now.duration_since(entry.0) >= Duration::from_secs(60) {
        *entry = (now, 0);
    }
    entry.1 += 1;
    entry.1 <= POSTS_PER_MINUTE
}

fn webhook_aad(addon: Uuid) -> Vec<u8> {
    format!("sovrel:addons:webhook:{addon}").into_bytes()
}

async fn webhook(state: &AppState, addon: Uuid) -> Result<Option<String>, String> {
    let row: Option<(Vec<u8>, Vec<u8>, i16)> = sqlx::query_as(
        "SELECT ciphertext, nonce, key_version FROM addon_discord WHERE addon_id = $1",
    )
    .bind(addon)
    .fetch_optional(&state.db)
    .await
    .map_err(unavailable)?;
    let Some((ct, nonce, version)) = row else {
        return Ok(None);
    };
    state
        .vault
        .decrypt(version, &ct, &nonce, &webhook_aad(addon))
        .map(|u| Some(u.to_string()))
        .map_err(|_| "The Discord channel couldn't be read; an admin should set it again".into())
}

pub async fn discord_send(state: &AppState, who: &Who, text: &str) -> Result<(), String> {
    if !who.reads.discord {
        return Err("This add-on didn't ask to post to Discord ([sovrel] discord = true)".into());
    }
    let text = text.trim();
    if text.is_empty() || text.chars().count() > MAX_POST {
        return Err(format!("A post is 1 to {MAX_POST} characters"));
    }
    let Some(url) = webhook(state, who.addon_id).await? else {
        return Err(
            "No Discord channel is set for this add-on; an admin sets one on Admin → Add-ons"
                .into(),
        );
    };
    if !take_post(who.addon_id) {
        return Err(format!(
            "More than {POSTS_PER_MINUTE} posts this minute; try again shortly"
        ));
    }
    post_as(&url, json!({ "content": text }), &who.name)
        .await
        .map_err(|e| format!("Discord didn't take the post: {e}"))?;
    let _ = sqlx::query(
        "INSERT INTO audit_logs (actor_account_id, action, target_type, target_id, metadata)
         VALUES ($1, 'addon.discord_posted', 'addon', $2, $3)",
    )
    .bind(who.caller)
    .bind(who.addon_id.to_string())
    .bind(json!({ "slug": who.slug, "characters": text.chars().count() }))
    .execute(&state.db)
    .await;
    Ok(())
}

// ---- Admin: the add-on's Discord channel -------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebhookInput {
    url: Option<String>,
}

/// `PUT /admin/addons/{slug}/discord`: sets (or with `null` clears) the add-on's webhook.
pub async fn set_webhook(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Json(input): Json<WebhookInput>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    super::require(&account)?;
    let url = input
        .url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty());
    if let Some(u) = url
        && !valid_webhook(u)
    {
        return Err(bad(
            "That isn't a Discord webhook link. Copy it from the channel's Integrations → Webhooks.",
        ));
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let id: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM addons WHERE slug = $1 AND status <> 'uninstalled'
           AND (manifest->'sovrel'->>'discord')::BOOLEAN IS TRUE",
    )
    .bind(&slug)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let Some(id) = id else {
        return Err(not_found("Add-on that posts to Discord"));
    };
    match url {
        Some(u) => {
            let sealed = state
                .vault
                .encrypt(u, &webhook_aad(id))
                .map_err(|e| bad(format!("Could not store the webhook: {e}")))?;
            sqlx::query(
                "INSERT INTO addon_discord (addon_id, ciphertext, nonce, key_version, set_by)
                 VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT (addon_id) DO UPDATE SET ciphertext = EXCLUDED.ciphertext,
                     nonce = EXCLUDED.nonce, key_version = EXCLUDED.key_version,
                     set_by = EXCLUDED.set_by, set_at = NOW()",
            )
            .bind(id)
            .bind(sealed.ciphertext)
            .bind(sealed.nonce)
            .bind(sealed.key_version)
            .bind(account.account_id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        }
        None => {
            sqlx::query("DELETE FROM addon_discord WHERE addon_id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }
    }
    audit(
        &mut tx,
        account.account_id,
        ip,
        "addon.discord_set",
        "addon",
        id,
        json!({ "slug": slug, "cleared": url.is_none() }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Pilots: consent to lend ESI ---------------------------------------------------------

#[derive(Serialize)]
pub struct Consent {
    slug: String,
    name: String,
    /// What the add-on borrows now, catalogue keys and labels.
    categories: Vec<Category>,
    /// What the pilot agreed to, if anything.
    agreed: Option<Vec<String>>,
    agreed_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Loans in the last 30 days, and for which characters.
    loans_30d: i64,
    characters: Vec<String>,
}

#[derive(Serialize)]
struct Category {
    key: String,
    label: String,
}

type ConsentRow = (
    String,
    String,
    serde_json::Value,
    Option<Vec<String>>,
    Option<chrono::DateTime<chrono::Utc>>,
    i64,
    Vec<String>,
);

/// `GET /me/addon-consents`: every enabled add-on that borrows ESI, with what the pilot agreed.
pub async fn my_consents(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<Vec<Consent>>, AdminError> {
    let rows: Vec<ConsentRow> = sqlx::query_as(
        "SELECT a.slug, a.name, a.manifest->'sovrel'->'esi_categories', c.esi_categories, c.agreed_at,
                (SELECT COUNT(*) FROM esi_token_loans l WHERE l.addon_id = a.id
                   AND l.account_id = $1 AND l.lent_at > NOW() - INTERVAL '30 days'),
                ARRAY(SELECT DISTINCT ch.character_name FROM esi_token_loans l
                      JOIN characters ch ON ch.character_id = l.character_id
                      WHERE l.addon_id = a.id AND l.account_id = $1
                        AND l.lent_at > NOW() - INTERVAL '30 days' ORDER BY 1)
         FROM addons a
         LEFT JOIN addon_consents c ON c.addon_id = a.id AND c.account_id = $1
         WHERE a.status = 'enabled'
           AND jsonb_array_length(COALESCE(a.manifest->'sovrel'->'esi_categories', '[]')) > 0
         ORDER BY a.name",
    )
    .bind(account.account_id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(
        rows.into_iter()
            .map(|r| {
                let keys: Vec<String> = serde_json::from_value(r.2).unwrap_or_default();
                Consent {
                    slug: r.0,
                    name: r.1,
                    categories: keys
                        .into_iter()
                        .map(|k| Category {
                            label: scopes::category(&k).map_or(k.clone(), |c| c.label.to_string()),
                            key: k,
                        })
                        .collect(),
                    agreed: r.3,
                    agreed_at: r.4,
                    loans_30d: r.5,
                    characters: r.6,
                }
            })
            .collect(),
    ))
}

/// `PUT /me/addon-consents/{slug}`: agrees to lend everything the add-on borrows now.
pub async fn agree(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(slug): Path<String>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let found: Option<(Uuid, serde_json::Value)> = sqlx::query_as(
        "SELECT id, manifest->'sovrel'->'esi_categories' FROM addons
         WHERE slug = $1 AND status = 'enabled'",
    )
    .bind(&slug)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let Some((id, cats)) = found else {
        return Err(not_found("Add-on"));
    };
    let cats: Vec<String> = serde_json::from_value(cats).unwrap_or_default();
    if cats.is_empty() {
        return Err(bad("This add-on doesn't borrow EVE access"));
    }
    sqlx::query(
        "INSERT INTO addon_consents (addon_id, account_id, esi_categories) VALUES ($1, $2, $3)
         ON CONFLICT (addon_id, account_id)
         DO UPDATE SET esi_categories = EXCLUDED.esi_categories, agreed_at = NOW()",
    )
    .bind(id)
    .bind(account.account_id)
    .bind(&cats)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "addon.consent_given",
        "addon",
        id,
        json!({ "slug": slug, "categories": cats }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /me/addon-consents/{slug}`: stops lending to the add-on from the next call.
pub async fn withdraw(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(slug): Path<String>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let id: Option<Uuid> = sqlx::query_scalar(
        "DELETE FROM addon_consents c USING addons a
         WHERE c.addon_id = a.id AND a.slug = $1 AND c.account_id = $2 RETURNING a.id",
    )
    .bind(&slug)
    .bind(account.account_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    if let Some(id) = id {
        audit(
            &mut tx,
            account.account_id,
            ip,
            "addon.consent_withdrawn",
            "addon",
            id,
            json!({ "slug": slug }),
        )
        .await?;
    }
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}
