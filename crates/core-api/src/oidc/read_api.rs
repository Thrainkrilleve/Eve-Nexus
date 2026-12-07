// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Read API for outside apps, under `/ext/v1`. Bearer-only: the credential is an access token
//! from this provider, sent in the `Authorization` header. Each endpoint needs a scope, and
//! every call re-checks the token, the client and the pilot's access (see
//! [`protocol::check_access_token`]). No cookies are read, so a browser session can't be used here.
//! See `docs/design/read-api.md`.

use axum::{
    Json,
    extract::{Query, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use super::{
    bearer,
    model::OAuthError,
    no_store,
    protocol::{self, AccessGrant},
};
use crate::{AppState, client_ip::ClientIp};

#[derive(Serialize, Debug, PartialEq)]
pub struct Named {
    pub id: i64,
    pub name: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct Character {
    pub character_id: i64,
    pub name: String,
    pub is_main: bool,
    pub corporation: Option<Named>,
    pub alliance: Option<Named>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Slugged {
    pub slug: String,
    pub name: String,
}

#[derive(Serialize, Debug)]
pub struct Membership {
    pub state: Option<Slugged>,
    pub groups: Vec<Slugged>,
}

#[derive(Serialize, Debug)]
pub struct Me {
    pub account_id: Uuid,
    pub scopes: Vec<String>,
    /// With `profile` or `eve`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main_character: Option<Character>,
    /// With `groups`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<Option<Slugged>>,
    /// With `groups`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<Slugged>>,
}

fn has(grant: &AccessGrant, scope: &str) -> bool {
    grant.scopes.iter().any(|s| s == scope)
}

/// Throttle, then the token. Query-string tokens are refused so they don't end up in logs.
async fn grant(
    state: &AppState,
    ip: Option<std::net::IpAddr>,
    headers: &HeaderMap,
    query: &std::collections::HashMap<String, String>,
) -> Result<AccessGrant, Response> {
    if !state
        .oidc_userinfo_throttle
        .allow(crate::throttle::bucket_ip(ip))
    {
        return Err(crate::throttle::too_many());
    }
    if query.contains_key("access_token") {
        return Err(OAuthError::invalid_request(
            "Send the access token in the Authorization header",
        )
        .into_response());
    }
    let Some(raw) = bearer(headers) else {
        return Err(OAuthError::invalid_token("Access token is required").into_response());
    };
    protocol::check_access_token(&state.db, &raw)
        .await
        .map_err(IntoResponse::into_response)
}

fn require(
    grant: &AccessGrant,
    scope: &'static str,
    message: &'static str,
) -> Result<(), Response> {
    if has(grant, scope) {
        Ok(())
    } else {
        Err(OAuthError::insufficient_scope(message).into_response())
    }
}

fn failed(e: sqlx::Error) -> Response {
    tracing::error!(error = %e, "read API query failed");
    OAuthError::server().into_response()
}

type Q = Query<std::collections::HashMap<String, String>>;

pub(super) async fn me(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Query(q): Q,
) -> Response {
    let grant = match grant(&state, ip, &headers, &q).await {
        Ok(g) => g,
        Err(r) => return r,
    };
    match load_me(&state.db, &grant).await {
        Ok(me) => no_store(Json(me).into_response()),
        Err(e) => failed(e),
    }
}

pub(super) async fn my_groups(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Query(q): Q,
) -> Response {
    let grant = match grant(&state, ip, &headers, &q).await {
        Ok(g) => g,
        Err(r) => return r,
    };
    if let Err(r) = require(&grant, "groups", "This needs the groups scope") {
        return r;
    }
    match load_membership(&state.db, grant.account_id).await {
        Ok(m) => no_store(Json(m).into_response()),
        Err(e) => failed(e),
    }
}

pub(super) async fn my_characters(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Query(q): Q,
) -> Response {
    let grant = match grant(&state, ip, &headers, &q).await {
        Ok(g) => g,
        Err(r) => return r,
    };
    if let Err(r) = require(&grant, "characters", "This needs the characters scope") {
        return r;
    }
    match load_characters(&state.db, grant.account_id, false).await {
        Ok(characters) => {
            no_store(Json(serde_json::json!({ "characters": characters })).into_response())
        }
        Err(e) => failed(e),
    }
}

pub async fn load_me(db: &PgPool, grant: &AccessGrant) -> Result<Me, sqlx::Error> {
    let main_character = if has(grant, "profile") || has(grant, "eve") {
        load_characters(db, grant.account_id, true).await?.pop()
    } else {
        None
    };
    let (state, groups) = if has(grant, "groups") {
        let m = load_membership(db, grant.account_id).await?;
        (Some(m.state), Some(m.groups))
    } else {
        (None, None)
    };
    Ok(Me {
        account_id: grant.account_id,
        scopes: super::model::canonical(&grant.scopes),
        main_character,
        state,
        groups,
    })
}

#[derive(sqlx::FromRow)]
struct CharacterRow {
    character_id: i64,
    character_name: String,
    is_main: bool,
    corporation_id: Option<i64>,
    corporation_name: Option<String>,
    alliance_id: Option<i64>,
    alliance_name: Option<String>,
}

/// The account's characters, main first, then by name. `main_only` returns at most the main.
pub async fn load_characters(
    db: &PgPool,
    account: Uuid,
    main_only: bool,
) -> Result<Vec<Character>, sqlx::Error> {
    let rows: Vec<CharacterRow> = sqlx::query_as(
        "SELECT c.character_id, c.character_name, c.is_main,
                c.corporation_id, corp.name AS corporation_name,
                c.alliance_id, ally.name AS alliance_name
         FROM characters c
         LEFT JOIN eve_entity_names corp ON corp.id = c.corporation_id AND corp.category = 'corporation'
         LEFT JOIN eve_entity_names ally ON ally.id = c.alliance_id AND ally.category = 'alliance'
         WHERE c.account_id = $1 AND (c.is_main OR NOT $2)
         ORDER BY c.is_main DESC, c.character_name, c.character_id",
    )
    .bind(account)
    .bind(main_only)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| Character {
            character_id: r.character_id,
            name: r.character_name,
            is_main: r.is_main,
            corporation: r.corporation_id.map(|id| Named {
                id,
                name: r.corporation_name,
            }),
            alliance: r.alliance_id.map(|id| Named {
                id,
                name: r.alliance_name,
            }),
        })
        .collect())
}

pub async fn load_membership(db: &PgPool, account: Uuid) -> Result<Membership, sqlx::Error> {
    let state: Option<(String, String)> = sqlx::query_as(
        "SELECT s.slug, s.name FROM accounts a JOIN states s ON s.id = a.state_id WHERE a.id = $1",
    )
    .bind(account)
    .fetch_optional(db)
    .await?;
    let groups: Vec<(String, String)> = sqlx::query_as(
        "SELECT g.slug, g.name FROM groups g
         JOIN group_memberships m ON m.group_id = g.id
         WHERE m.account_id = $1
         ORDER BY g.slug",
    )
    .bind(account)
    .fetch_all(db)
    .await?;
    Ok(Membership {
        state: state.map(|(slug, name)| Slugged { slug, name }),
        groups: groups
            .into_iter()
            .map(|(slug, name)| Slugged { slug, name })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant_with(scopes: &[&str]) -> AccessGrant {
        AccessGrant {
            account_id: Uuid::nil(),
            scopes: scopes.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn scope_checks() {
        let g = grant_with(&["openid", "groups"]);
        assert!(require(&g, "groups", "x").is_ok());
        let denied = require(&g, "characters", "x").unwrap_err();
        assert_eq!(denied.status(), axum::http::StatusCode::FORBIDDEN);
        assert_eq!(
            denied.headers()["www-authenticate"],
            "Bearer error=\"insufficient_scope\""
        );
    }

    #[test]
    fn me_leaves_out_unscoped_fields() {
        let me = Me {
            account_id: Uuid::nil(),
            scopes: vec!["openid".into()],
            main_character: None,
            state: None,
            groups: None,
        };
        let v = serde_json::to_value(&me).unwrap();
        assert_eq!(v.as_object().unwrap().len(), 2, "{v}");
        let with_groups = Me {
            state: Some(None),
            groups: Some(vec![]),
            ..me
        };
        let v = serde_json::to_value(&with_groups).unwrap();
        assert!(v["state"].is_null() && v.get("state").is_some(), "{v}");
        assert_eq!(v["groups"], serde_json::json!([]));
    }
}
