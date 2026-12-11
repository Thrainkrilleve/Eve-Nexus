// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! ESI token loan for apps (`docs/design/esi-token-loan.md`). An app that signs in with Sovrel
//! asks for a short-lived EVE access token for one of a pilot's characters, so it needs no EVE
//! application of its own.
//!
//! `POST /ext/v1/esi-token`, authenticated with the app's client id and secret (HTTP Basic, or
//! `client_id` / `client_secret` in the JSON body), body `{"character_id": 123}`. The answer is
//! `{access_token, expires_in, scopes, character_id}`: an access token only, never a refresh
//! token. A token is lent only when all of these hold, checked on every call:
//!
//! - the app is enabled, confidential, and declares ESI categories;
//! - the character's pilot agreed to lend those categories to this app (consent screen) and
//!   the app's access rules still let the pilot in;
//! - the character has a working token and still shares the category (Characters page).
//!
//! The token is refreshed at CCP asking for only the scopes of the categories left, so the app
//! can't use anything else. It is kept in memory until shortly before it expires and handed out
//! again to the same app; only tokens fetched from CCP are written to `esi_token_loans` and the
//! audit log. Every refusal is the same 404, so an app can't probe which characters exist.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{model::OAuthError, no_store, protocol};
use crate::{AppState, client_ip::ClientIp, scopes, throttle, tokens};

/// A lent token is handed out again until this long before it expires.
const REUSE_MARGIN: Duration = Duration::from_secs(120);

#[derive(Deserialize)]
pub(super) struct LoanBody {
    character_id: i64,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    client_secret: String,
}

struct Lent {
    token: Zeroizing<String>,
    scopes: Vec<String>,
    usable_until: SystemTime,
    expires_at: SystemTime,
}

/// Tokens lent to apps and add-ons, keyed by borrower (an app's or an add-on's id) and
/// character. Separate from Sovrel's own token cache.
#[derive(Default)]
pub struct LoanCache {
    entries: Mutex<HashMap<(Uuid, i64), Lent>>,
}

impl LoanCache {
    pub(crate) fn get(
        &self,
        client: Uuid,
        character: i64,
        scopes: &[String],
    ) -> Option<(String, u64)> {
        let now = SystemTime::now();
        let mut entries = self.entries.lock().ok()?;
        let hit = entries.get(&(client, character))?;
        if now >= hit.usable_until || hit.scopes != scopes {
            entries.remove(&(client, character));
            return None;
        }
        let left = hit.expires_at.duration_since(now).ok()?.as_secs();
        Some((hit.token.as_str().to_string(), left))
    }

    pub(crate) fn put(
        &self,
        client: Uuid,
        character: i64,
        token: &Zeroizing<String>,
        scopes: &[String],
        exp: i64,
    ) {
        let expires_at = UNIX_EPOCH + Duration::from_secs(exp.max(0) as u64);
        let Some(usable_until) = expires_at.checked_sub(REUSE_MARGIN) else {
            return;
        };
        if let Ok(mut entries) = self.entries.lock() {
            if entries.len() > 4096 {
                let now = SystemTime::now();
                entries.retain(|_, l| l.usable_until > now);
            }
            entries.insert(
                (client, character),
                Lent {
                    token: token.clone(),
                    scopes: scopes.to_vec(),
                    usable_until,
                    expires_at,
                },
            );
        }
    }
}

fn no_token() -> Response {
    OAuthError::new(
        StatusCode::NOT_FOUND,
        "no_token",
        "No ESI token can be lent for this character",
    )
    .into_response()
}

/// The categories that can be lent: the app's, agreed by the pilot, not switched off for the
/// character, and fully in its token. Catalogue order.
pub(crate) fn lendable(
    app: &[String],
    agreed: &[String],
    restricted: &[String],
    granted_scopes: &[String],
) -> Vec<&'static str> {
    scopes::CATEGORIES
        .iter()
        .filter(|c| app.iter().any(|k| k == c.key))
        .filter(|c| agreed.iter().any(|k| k == c.key))
        .filter(|c| !restricted.iter().any(|k| k == c.key))
        .filter(|c| scopes::category_granted(c.key, granted_scopes))
        .map(|c| c.key)
        .collect()
}

/// The scopes to ask CCP for: the categories' scopes the token really holds. Sorted.
pub(crate) fn loan_scopes(categories: &[&str], granted_scopes: &[String]) -> Vec<String> {
    scopes::scopes_of(categories)
        .into_iter()
        .filter(|s| granted_scopes.iter().any(|g| g == s))
        .collect()
}

#[derive(sqlx::FromRow)]
struct Holder {
    account_id: Uuid,
    granted_scopes: Vec<String>,
    status: String,
}

pub(super) async fn lend(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    body: Result<Json<LoanBody>, JsonRejection>,
) -> Response {
    let Ok(Json(req)) = body else {
        return OAuthError::invalid_request("Send {\"character_id\": <id>} as JSON")
            .into_response();
    };
    let mut creds = protocol::TokenInput {
        client_id: req.client_id,
        client_secret: req.client_secret,
        ..Default::default()
    };
    if let Err(e) = protocol::apply_basic(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        &mut creds,
    ) {
        return e.into_response();
    }
    if !throttle::allow_oidc_token(
        &state.oidc_token_ip_throttle,
        &state.oidc_token_throttle,
        &creds.client_id,
        ip,
    ) {
        return throttle::too_many();
    }
    let client =
        match protocol::authenticate(&state.db, &creds.client_id, &creds.client_secret, ip).await {
            Ok(c) => c,
            Err(e) => return e.into_response(),
        };
    if !client.enabled || client.kind != "confidential" || client.esi_categories.is_empty() {
        return OAuthError::new(
            StatusCode::FORBIDDEN,
            "unauthorized_client",
            "This app may not borrow ESI tokens",
        )
        .into_response();
    }

    let failed = |e: sqlx::Error| {
        tracing::error!(error = %e, "ESI token loan lookup failed");
        OAuthError::server().into_response()
    };
    let holder: Option<Holder> = match sqlx::query_as(
        "SELECT c.account_id, t.granted_scopes, t.status::text AS status
         FROM characters c JOIN esi_tokens t USING (character_id)
         WHERE c.character_id = $1",
    )
    .bind(req.character_id)
    .fetch_optional(&state.db)
    .await
    {
        Ok(h) => h,
        Err(e) => return failed(e),
    };
    let Some(holder) = holder else {
        return no_token();
    };
    if holder.status != "valid" {
        return no_token();
    }
    let agreed = match protocol::grant_esi(&state.db, holder.account_id, client.id).await {
        Ok(Some(a)) => a,
        Ok(None) => return no_token(),
        Err(e) => return failed(e),
    };
    match protocol::account_may(&state.db, client.id, holder.account_id).await {
        Ok(true) => {}
        Ok(false) => return no_token(),
        Err(e) => return failed(e),
    }
    let restricted = match scopes::restricted_categories(&state.db, req.character_id).await {
        Ok(r) => r,
        Err(e) => return failed(e),
    };
    let categories = lendable(
        &client.esi_categories,
        &agreed,
        &restricted,
        &holder.granted_scopes,
    );
    let wanted = loan_scopes(&categories, &holder.granted_scopes);
    if wanted.is_empty() {
        return no_token();
    }

    if let Some((token, left)) = state
        .esi_loan_cache
        .get(client.id, req.character_id, &wanted)
    {
        return answer(&token, left, &wanted, req.character_id);
    }
    let (token, lent_scopes, exp) =
        match tokens::narrowed_access_token(&state, req.character_id, &wanted).await {
            Ok(t) => t,
            Err(tokens::RefreshError::Transient(reason)) => {
                tracing::warn!(character_id = req.character_id, %reason, "ESI token loan failed");
                return OAuthError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "temporarily_unavailable",
                    "EVE SSO could not be reached; try again later",
                )
                .into_response();
            }
            Err(_) => return no_token(),
        };
    let lent_scopes = if lent_scopes.is_empty() {
        wanted.clone()
    } else {
        lent_scopes
    };
    // Never hand out more than was asked for, even if CCP answered with more.
    if lent_scopes.iter().any(|s| !wanted.contains(s)) {
        tracing::error!(
            character_id = req.character_id,
            "EVE SSO returned more scopes than asked for; the loan was refused"
        );
        return no_token();
    }
    let categories: Vec<String> = categories.iter().map(|c| (*c).to_string()).collect();
    let mut tx = match state.db.begin().await {
        Ok(tx) => tx,
        Err(e) => return failed(e),
    };
    let logged = async {
        sqlx::query(
            "INSERT INTO esi_token_loans (client_id, account_id, character_id, categories)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(client.id)
        .bind(holder.account_id)
        .bind(req.character_id)
        .bind(&categories)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO audit_logs (actor_account_id, action, target_type, target_id, metadata, client_ip)
             VALUES (NULL, 'esi.token_lent', 'character', $1, $2, $3::inet)",
        )
        .bind(req.character_id.to_string())
        .bind(json!({
            "client_id": client.client_id,
            "app": client.name,
            "account_id": holder.account_id,
            "categories": categories,
        }))
        .bind(ip.map(|i| i.to_string()))
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    }
    .await;
    if let Err(e) = logged {
        // A loan that can't be recorded isn't handed out.
        return failed(e);
    }
    // Cached only once recorded, so a cache hit is always a recorded loan.
    state
        .esi_loan_cache
        .put(client.id, req.character_id, &token.token, &wanted, exp);
    let left = (exp - chrono::Utc::now().timestamp()).max(0) as u64;
    answer(&token.token, left, &wanted, req.character_id)
}

fn answer(token: &str, expires_in: u64, scopes: &[String], character_id: i64) -> Response {
    no_store(
        Json(json!({
            "access_token": token,
            "token_type": "Bearer",
            "expires_in": expires_in,
            "scopes": scopes,
            "character_id": character_id,
        }))
        .into_response(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    const LOCATION: &[&str] = &[
        "esi-location.read_location.v1",
        "esi-location.read_online.v1",
        "esi-location.read_ship_type.v1",
    ];

    #[test]
    fn lends_only_what_app_pilot_and_token_all_allow() {
        let mut token = v(LOCATION);
        token.push("esi-wallet.read_character_wallet.v1".into());
        token.push("publicData".into());
        let app = v(&["location", "wallet", "mail"]);
        // The pilot agreed to location and mail, not wallet; the token has no mail scope.
        let agreed = v(&["location", "mail"]);
        assert_eq!(lendable(&app, &agreed, &[], &token), vec!["location"]);
        // Switching location off on Characters stops the loan.
        assert!(lendable(&app, &agreed, &v(&["location"]), &token).is_empty());
        // An app that no longer declares a category can't borrow it, whatever was agreed.
        assert!(lendable(&v(&["mail"]), &agreed, &[], &token).is_empty());
    }

    #[test]
    fn a_partly_granted_category_is_not_lent() {
        let token = v(&["esi-location.read_location.v1"]);
        assert!(lendable(&v(&["location"]), &v(&["location"]), &[], &token).is_empty());
    }

    #[test]
    fn loan_scopes_stay_inside_the_token() {
        // Skills carries structure names along, which this token lacks: it isn't asked for.
        let token = v(&[
            "esi-skills.read_skills.v1",
            "esi-skills.read_skillqueue.v1",
            "esi-clones.read_clones.v1",
            "esi-clones.read_implants.v1",
            "esi-wallet.read_character_wallet.v1",
        ]);
        let scopes = loan_scopes(&["skills"], &token);
        assert_eq!(scopes.len(), 4);
        assert!(!scopes.iter().any(|s| s.contains("wallet")));
        assert!(!scopes.iter().any(|s| s.contains("structures")));
    }

    #[test]
    fn cache_answers_the_same_app_and_scopes_only() {
        let cache = LoanCache::default();
        let app = Uuid::new_v4();
        let scopes = v(LOCATION);
        let exp = chrono::Utc::now().timestamp() + 1200;
        cache.put(app, 7, &Zeroizing::new("tok".into()), &scopes, exp);
        let (tok, left) = cache.get(app, 7, &scopes).expect("cached");
        assert_eq!(tok, "tok");
        assert!(left > 1100);
        assert!(cache.get(Uuid::new_v4(), 7, &scopes).is_none());
        assert!(cache.get(app, 8, &scopes).is_none());
        // Narrower scopes now (a category switched off): not served from cache, and dropped.
        assert!(cache.get(app, 7, &scopes[..1]).is_none());
        assert!(cache.get(app, 7, &scopes).is_none());
        // Nearly expired tokens are not handed out.
        cache.put(
            app,
            9,
            &Zeroizing::new("old".into()),
            &scopes,
            chrono::Utc::now().timestamp() + 60,
        );
        assert!(cache.get(app, 9, &scopes).is_none());
    }
}
