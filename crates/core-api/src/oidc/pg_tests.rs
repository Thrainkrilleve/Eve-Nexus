// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! End-to-end OIDC checks on a real database. Skipped unless DATABASE_URL is set.
//! Names, ids and the redirect host are placeholders.

use super::{
    crypto,
    protocol::{self, AuthorizeInput, AuthorizeOutput, TokenInput},
    registry::{self, ClientBody, RuleIn},
};
use crate::vault::TokenVault;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use sqlx::PgPool;
use uuid::Uuid;

const ISSUER: &str = "https://auth.example.com";
const REDIRECT: &str = "https://wiki.example.com/callback";

async fn connect() -> Option<(PgPool, sqlx::PgConnection, TokenVault)> {
    let url = std::env::var("DATABASE_URL").ok()?;
    let lock = crate::exclusive_db_test(&url).await;
    let db = PgPool::connect(&url).await.expect("connect DATABASE_URL");
    sqlx::migrate!("../../migrations")
        .run(&db)
        .await
        .expect("apply migrations");
    let vault = TokenVault::from_env_str(
        "1:00000000000000000000000000000000000000000000000000000000000000aa",
    )
    .unwrap();
    Some((db, lock, vault))
}

fn pkce() -> (String, String) {
    let verifier = crypto::random_url_safe(32);
    let challenge = crypto::s256_challenge(&verifier);
    (verifier, challenge)
}

fn auth_input(client_id: &str, challenge: &str, scope: &str) -> AuthorizeInput {
    AuthorizeInput {
        response_type: "code".into(),
        client_id: client_id.into(),
        redirect_uri: REDIRECT.into(),
        scope: scope.into(),
        state: "state-demo".into(),
        nonce: "nonce-demo".into(),
        code_challenge: challenge.into(),
        code_challenge_method: "S256".into(),
        prompt: String::new(),
        response_mode: String::new(),
        max_age: String::new(),
    }
}

fn signed_in(account: Uuid) -> Option<protocol::PilotSession> {
    Some(protocol::PilotSession {
        account_id: account,
        authenticated_at: chrono::Utc::now(),
    })
}

fn query_of(url: &str, key: &str) -> String {
    let absolute = if url.starts_with('/') {
        format!("https://auth.example.com{url}")
    } else {
        url.to_string()
    };
    url::Url::parse(&absolute)
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}

async fn obtain_code(db: &PgPool, account: Uuid, client_id: &str, scope: &str) -> (String, String) {
    let (verifier, challenge) = pkce();
    let out = protocol::authorize(
        db,
        signed_in(account),
        &auth_input(client_id, &challenge, scope),
        None,
    )
    .await;
    let url = match out {
        AuthorizeOutput::Redirect(url) => url,
        AuthorizeOutput::Login(_) | AuthorizeOutput::Reauthenticate(_) => {
            panic!("account was signed in")
        }
        AuthorizeOutput::Reject(code, msg) => panic!("authorize rejected: {code} {msg}"),
    };
    let code = if url.contains("code=") {
        query_of(&url, "code")
    } else {
        let txn: Uuid = query_of(&url, "txn").parse().unwrap_or_else(|e| {
            panic!("consent txn ({e}) from {url}");
        });
        let view = protocol::consent_view(db, account, txn).await.unwrap();
        assert!(view.needs_consent || url.contains("/oauth/consent"));
        let back = protocol::consent_submit(db, account, txn, true, None, chrono::Utc::now())
            .await
            .unwrap();
        assert_eq!(query_of(&back, "state"), "state-demo");
        query_of(&back, "code")
    };
    assert!(code.starts_with("svcd_"), "{code}");
    (code, verifier)
}

fn token_input(
    grant: &str,
    client_id: &str,
    secret: &str,
    code: &str,
    verifier: &str,
    refresh: &str,
) -> TokenInput {
    TokenInput {
        grant_type: grant.into(),
        code: code.into(),
        redirect_uri: REDIRECT.into(),
        code_verifier: verifier.into(),
        refresh_token: refresh.into(),
        client_id: client_id.into(),
        client_secret: secret.into(),
        scope: String::new(),
    }
}

fn verify_id_token(token: &str, jwks: &serde_json::Value, client_id: &str) -> serde_json::Value {
    let header = decode_header(token).unwrap();
    let kid = header.kid.expect("kid");
    assert_eq!(header.alg, Algorithm::ES256);
    let jwk = jwks["keys"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["kid"] == kid)
        .expect("kid published")
        .clone();
    let parsed: jsonwebtoken::jwk::Jwk = serde_json::from_value(jwk).unwrap();
    let key = DecodingKey::from_jwk(&parsed).unwrap();
    let mut validation = Validation::new(Algorithm::ES256);
    validation.set_issuer(&[ISSUER]);
    validation.set_audience(&[client_id]);
    decode::<serde_json::Value>(token, &key, &validation)
        .unwrap()
        .claims
}

#[tokio::test]
async fn code_pkce_refresh_and_denials() {
    let Some((db, _lock, vault)) = connect().await else {
        eprintln!("DATABASE_URL not set; skipping");
        return;
    };
    let n = rand::random::<u32>();
    let state_slug = format!("oidc-demo-{n}");
    let group_slug = format!("oidc-group-{n}");
    let state_id: Uuid = sqlx::query_scalar(
        "INSERT INTO states (slug, name, priority)
         SELECT $1, 'Demo State', COALESCE(MAX(priority), 0) + 1 FROM states
         RETURNING id",
    )
    .bind(&state_slug)
    .fetch_one(&db)
    .await
    .unwrap();
    let group_id: Uuid = sqlx::query_scalar(
        "INSERT INTO groups (slug, name, kind) VALUES ($1, 'Demo Group', 'hidden') RETURNING id",
    )
    .bind(&group_slug)
    .fetch_one(&db)
    .await
    .unwrap();

    let member = Uuid::new_v4();
    let outsider = Uuid::new_v4();
    let admin = Uuid::new_v4();
    for (id, state, superadmin) in [
        (member, Some(state_id), false),
        (outsider, None, false),
        (admin, None, true),
    ] {
        sqlx::query("INSERT INTO accounts (id, state_id, is_superadmin) VALUES ($1, $2, $3)")
            .bind(id)
            .bind(state)
            .bind(superadmin)
            .execute(&db)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO group_memberships (group_id, account_id) VALUES ($1, $2)")
        .bind(group_id)
        .bind(member)
        .execute(&db)
        .await
        .unwrap();

    let character_id = 2_110_000_000 + (n as i64 % 50_000_000);
    let corp_id = 98_100_000 + (n as i64 % 1000);
    let alliance_id = 99_100_000 + (n as i64 % 1000);
    sqlx::query(
        "INSERT INTO characters (character_id, account_id, character_name, owner_hash, is_main, corporation_id, alliance_id)
         VALUES ($1, $2, 'Demo Pilot', 'demo-owner', TRUE, $3, $4)",
    )
    .bind(character_id)
    .bind(member)
    .bind(corp_id)
    .bind(alliance_id)
    .execute(&db)
    .await
    .unwrap();
    for (id, cat, name) in [
        (corp_id, "corporation", "Demo Corp"),
        (alliance_id, "alliance", "Demo Alliance"),
    ] {
        sqlx::query(
            "INSERT INTO eve_entity_names (id, category, name) VALUES ($1, $2, $3)
             ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name, category = EXCLUDED.category",
        )
        .bind(id)
        .bind(cat)
        .bind(name)
        .execute(&db)
        .await
        .unwrap();
    }

    let scope = "openid profile groups eve offline_access";
    let created = registry::create_client(
        &db,
        admin,
        None,
        &ClientBody {
            name: "Demo Wiki".into(),
            kind: "confidential".into(),
            redirect_uris: vec![REDIRECT.into(), "http://127.0.0.1:8080/callback".into()],
            allowed_scopes: scope.split_whitespace().map(str::to_string).collect(),
            allow_refresh: true,
            enabled: true,
            rules: vec![RuleIn {
                state_id: Some(state_id),
                group_id: None,
            }],
            esi_categories: vec![],
            manifest_url: None,
            setup_uri: None,
            launch_url: None,
            in_menu: None,
        },
    )
    .await
    .unwrap();
    let client_id = created.client.client_id.clone();
    let secret = created.client_secret.expect("confidential secret");
    assert!(!secret.is_empty());
    assert!(
        registry::create_client(
            &db,
            admin,
            None,
            &ClientBody {
                name: "Bad".into(),
                kind: "confidential".into(),
                redirect_uris: vec!["http://wiki.example.com/callback".into()],
                allowed_scopes: vec!["openid".into()],
                allow_refresh: false,
                enabled: true,
                rules: vec![],
                esi_categories: vec![],
                manifest_url: None,
                setup_uri: None,
                launch_url: None,
                in_menu: None,
            },
        )
        .await
        .is_err(),
        "http is refused off loopback"
    );

    // Wrong verifier burns the code. The real verifier cannot be retried.
    let (code, verifier) = obtain_code(&db, member, &client_id, scope).await;
    let wrong = protocol::issue_token(
        &db,
        &vault,
        ISSUER,
        &token_input(
            "authorization_code",
            &client_id,
            &secret,
            &code,
            "not-the-verifier-not-the-verifier-not-the",
            "",
        ),
        None,
    )
    .await;
    assert_eq!(wrong.unwrap_err().description, "PKCE verification failed");
    let retried = protocol::issue_token(
        &db,
        &vault,
        ISSUER,
        &token_input(
            "authorization_code",
            &client_id,
            &secret,
            &code,
            &verifier,
            "",
        ),
        None,
    )
    .await;
    assert!(retried.is_err(), "burned code must not be reused");

    // Happy path: code, ID token, userinfo, refresh rotation, reuse detection.
    let (code, verifier) = obtain_code(&db, member, &client_id, scope).await;
    let mismatch = protocol::issue_token(
        &db,
        &vault,
        ISSUER,
        &TokenInput {
            redirect_uri: "https://wiki.example.com/other".into(),
            ..token_input(
                "authorization_code",
                &client_id,
                &secret,
                &code,
                &verifier,
                "",
            )
        },
        None,
    )
    .await;
    assert_eq!(
        mismatch.unwrap_err().description,
        "redirect_uri does not match"
    );

    let (code, verifier) = obtain_code(&db, member, &client_id, scope).await;
    let tokens = protocol::issue_token(
        &db,
        &vault,
        ISSUER,
        &token_input(
            "authorization_code",
            &client_id,
            &secret,
            &code,
            &verifier,
            "",
        ),
        None,
    )
    .await
    .unwrap();
    assert_eq!(tokens.token_type, "Bearer");
    assert!(tokens.refresh_token.is_some());
    let jwks = crypto::jwks(&db, &vault).await.unwrap();
    let claims = verify_id_token(&tokens.id_token, &jwks, &client_id);
    assert_eq!(claims["sub"], member.to_string());
    assert_eq!(claims["name"], "Demo Pilot");
    assert_eq!(claims["nonce"], "nonce-demo");
    assert_eq!(claims["eve_character_id"], character_id);
    assert_eq!(claims["corporation_name"], "Demo Corp");
    assert_eq!(claims["alliance_name"], "Demo Alliance");
    assert_eq!(claims["state"], state_slug);
    assert!(
        claims["groups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g == group_slug.as_str())
    );
    assert_eq!(claims["eve"]["character_id"], character_id);
    let info = protocol::userinfo(&db, &tokens.access_token).await.unwrap();
    assert_eq!(info["sub"], member.to_string());
    assert!(info.get("iss").is_none(), "userinfo is not an ID token");

    let reused = protocol::issue_token(
        &db,
        &vault,
        ISSUER,
        &token_input(
            "authorization_code",
            &client_id,
            &secret,
            &code,
            &verifier,
            "",
        ),
        None,
    )
    .await;
    assert_eq!(
        reused.unwrap_err().description,
        "Authorization code was already used"
    );
    let rt = tokens.refresh_token.clone().unwrap();
    let after_reuse = protocol::issue_token(
        &db,
        &vault,
        ISSUER,
        &token_input("refresh_token", &client_id, &secret, "", "", &rt),
        None,
    )
    .await;
    assert!(
        after_reuse.is_err(),
        "code reuse revokes the refresh family"
    );

    let (code, verifier) = obtain_code(&db, member, &client_id, scope).await;
    let first = protocol::issue_token(
        &db,
        &vault,
        ISSUER,
        &token_input(
            "authorization_code",
            &client_id,
            &secret,
            &code,
            &verifier,
            "",
        ),
        None,
    )
    .await
    .unwrap();
    let rt1 = first.refresh_token.unwrap();
    let second = protocol::issue_token(
        &db,
        &vault,
        ISSUER,
        &token_input("refresh_token", &client_id, &secret, "", "", &rt1),
        None,
    )
    .await
    .unwrap();
    let rt2 = second.refresh_token.expect("rotated refresh");
    assert_ne!(rt1, rt2);
    sqlx::query(
        "UPDATE oidc_refresh_tokens SET rotated_at = NOW() - INTERVAL '31 seconds'
         WHERE token_hash = $1",
    )
    .bind(crypto::sha256(&rt1))
    .execute(&db)
    .await
    .unwrap();
    let reuse = protocol::issue_token(
        &db,
        &vault,
        ISSUER,
        &token_input("refresh_token", &client_id, &secret, "", "", &rt1),
        None,
    )
    .await;
    assert_eq!(
        reuse.unwrap_err().description,
        "Refresh token was already used"
    );
    let family_dead = protocol::issue_token(
        &db,
        &vault,
        ISSUER,
        &token_input("refresh_token", &client_id, &secret, "", "", &rt2),
        None,
    )
    .await;
    assert!(family_dead.is_err(), "reuse revokes the new refresh too");

    protocol::revoke_token(
        &db,
        &client_id,
        &secret,
        &second.access_token,
        "access_token",
        None,
    )
    .await
    .unwrap();
    assert!(protocol::userinfo(&db, &second.access_token).await.is_err());

    // Disabled client is refused at authorize and at the token endpoint, and does not burn a code.
    let (code, verifier) = obtain_code(&db, member, &client_id, scope).await;
    sqlx::query("UPDATE oidc_clients SET enabled = FALSE WHERE client_id = $1")
        .bind(&client_id)
        .execute(&db)
        .await
        .unwrap();
    let (_, challenge) = pkce();
    match protocol::authorize(
        &db,
        signed_in(member),
        &auth_input(&client_id, &challenge, scope),
        None,
    )
    .await
    {
        AuthorizeOutput::Redirect(url) => {
            assert_eq!(query_of(&url, "error"), "unauthorized_client")
        }
        _ => panic!("expected an error redirect"),
    }
    let denied = protocol::issue_token(
        &db,
        &vault,
        ISSUER,
        &token_input(
            "authorization_code",
            &client_id,
            &secret,
            &code,
            &verifier,
            "",
        ),
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(denied.error, "unauthorized_client");
    sqlx::query("UPDATE oidc_clients SET enabled = TRUE WHERE client_id = $1")
        .bind(&client_id)
        .execute(&db)
        .await
        .unwrap();
    let still = protocol::issue_token(
        &db,
        &vault,
        ISSUER,
        &token_input(
            "authorization_code",
            &client_id,
            &secret,
            &code,
            &verifier,
            "",
        ),
        None,
    )
    .await
    .unwrap();
    assert!(!still.access_token.is_empty());

    // No rules: members are refused, superadmins are not.
    let open = registry::create_client(
        &db,
        admin,
        None,
        &ClientBody {
            name: "Demo Public".into(),
            kind: "public".into(),
            redirect_uris: vec![REDIRECT.into()],
            allowed_scopes: vec!["openid".into(), "profile".into()],
            allow_refresh: false,
            enabled: true,
            rules: vec![],
            esi_categories: vec![],
            manifest_url: None,
            setup_uri: None,
            launch_url: None,
            in_menu: None,
        },
    )
    .await
    .unwrap();
    assert!(open.client_secret.is_none());
    let (_, challenge) = pkce();
    match protocol::authorize(
        &db,
        signed_in(member),
        &auth_input(&open.client.client_id, &challenge, "openid profile"),
        None,
    )
    .await
    {
        AuthorizeOutput::Redirect(url) => assert_eq!(query_of(&url, "error"), "access_denied"),
        _ => panic!("member must be denied when the client has no rules"),
    }
    match protocol::authorize(
        &db,
        signed_in(admin),
        &auth_input(&open.client.client_id, &challenge, "openid profile"),
        None,
    )
    .await
    {
        AuthorizeOutput::Redirect(url) => assert!(url.contains("/oauth/consent"), "{url}"),
        _ => panic!("superadmin can start consent when there are no rules"),
    }
    match protocol::authorize(
        &db,
        signed_in(outsider),
        &auth_input(&client_id, &challenge, scope),
        None,
    )
    .await
    {
        AuthorizeOutput::Redirect(url) => assert_eq!(query_of(&url, "error"), "access_denied"),
        _ => panic!("outsider is outside the State rule"),
    }
    match protocol::authorize(
        &db,
        signed_in(member),
        &AuthorizeInput {
            redirect_uri: "https://evil.example.com/callback".into(),
            ..auth_input(&client_id, &challenge, scope)
        },
        None,
    )
    .await
    {
        AuthorizeOutput::Reject(code, _) => assert_eq!(code, axum::http::StatusCode::BAD_REQUEST),
        _ => panic!("a redirect mismatch must not redirect"),
    }

    sqlx::query("UPDATE accounts SET blacklisted_at = NOW() WHERE id = $1")
        .bind(member)
        .execute(&db)
        .await
        .unwrap();
    match protocol::authorize(
        &db,
        signed_in(member),
        &auth_input(&client_id, &challenge, scope),
        None,
    )
    .await
    {
        AuthorizeOutput::Redirect(url) => assert_eq!(query_of(&url, "error"), "access_denied"),
        _ => panic!("a blacklisted account cannot start a new sign-in"),
    }

    let old_kid = decode_header(&still.id_token).unwrap().kid.unwrap();
    let new_kid = crypto::rotate(&db, &vault).await.unwrap();
    assert_ne!(old_kid, new_kid);
    let jwks = crypto::jwks(&db, &vault).await.unwrap();
    let kids: Vec<&str> = jwks["keys"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|k| k["kid"].as_str())
        .collect();
    assert!(
        kids.contains(&old_kid.as_str()),
        "retired key stays published"
    );
    assert!(kids.contains(&new_kid.as_str()));
    verify_id_token(&still.id_token, &jwks, &client_id);

    let reasons: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT metadata->>'reason' FROM audit_logs
         WHERE action = 'oidc.token_denied' AND created_at > NOW() - INTERVAL '10 minutes'",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    for reason in [
        "bad_verifier",
        "code_reused",
        "redirect_mismatch",
        "access_denied",
        "client_disabled",
        "refresh_reused",
    ] {
        assert!(
            reasons.iter().any(|r| r == reason),
            "missing audit reason {reason}: {reasons:?}"
        );
    }
    let created_audit: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM audit_logs WHERE action = 'oidc.client_created' AND target_id = $1",
    )
    .bind(created.client.id.to_string())
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(created_audit, 1);

    // Public client exchanges with no secret.
    let (code, verifier) = obtain_code(&db, admin, &open.client.client_id, "openid profile").await;
    let public_tokens = protocol::issue_token(
        &db,
        &vault,
        ISSUER,
        &token_input(
            "authorization_code",
            &open.client.client_id,
            "",
            &code,
            &verifier,
            "",
        ),
        None,
    )
    .await
    .unwrap();
    assert!(public_tokens.refresh_token.is_none());
    let with_secret = protocol::issue_token(
        &db,
        &vault,
        ISSUER,
        &token_input(
            "authorization_code",
            &open.client.client_id,
            "svs_nope",
            "svcd_unused",
            &verifier,
            "",
        ),
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(with_secret.error, "invalid_client");
    assert!(public_tokens.access_token.starts_with("svat_"));

    let (_, challenge) = pkce();
    let mut plain = auth_input(&client_id, &challenge, scope);
    plain.code_challenge_method = "plain".into();
    plain.code_challenge = "a".repeat(43);
    match protocol::authorize(&db, signed_in(member), &plain, None).await {
        AuthorizeOutput::Redirect(url) => assert_eq!(query_of(&url, "error"), "invalid_request"),
        _ => panic!("plain PKCE must be rejected"),
    }
    let mut login = auth_input(&client_id, &challenge, scope);
    login.prompt = "login".into();
    assert!(matches!(
        protocol::authorize(&db, signed_in(member), &login, None).await,
        AuthorizeOutput::Reauthenticate(_)
    ));
    login.prompt = "none".into();
    login.max_age = "0".into();
    match protocol::authorize(&db, signed_in(member), &login, None).await {
        AuthorizeOutput::Redirect(url) => assert_eq!(query_of(&url, "error"), "login_required"),
        _ => panic!("prompt=none with a stale session must not show a screen"),
    }

    sqlx::query("UPDATE accounts SET blacklisted_at = NULL WHERE id = $1")
        .bind(member)
        .execute(&db)
        .await
        .unwrap();
    let mut again = auth_input(&client_id, &challenge, scope);
    again.prompt = "login".into();
    let txn = match protocol::authorize(&db, signed_in(member), &again, None).await {
        AuthorizeOutput::Reauthenticate(id) => id,
        _ => panic!("prompt=login must ask for a new sign-in"),
    };
    let stale = protocol::consent_submit(
        &db,
        member,
        txn,
        true,
        None,
        chrono::Utc::now() - chrono::Duration::minutes(5),
    )
    .await
    .unwrap();
    assert_eq!(query_of(&stale, "error"), "login_required");
    let txn = match protocol::authorize(&db, signed_in(member), &again, None).await {
        AuthorizeOutput::Reauthenticate(id) => id,
        _ => panic!("prompt=login must ask for a new sign-in"),
    };
    let fresh = protocol::consent_submit(&db, member, txn, true, None, chrono::Utc::now())
        .await
        .unwrap();
    assert!(query_of(&fresh, "code").starts_with("svcd_"), "{fresh}");
    let (code, verifier) = obtain_code(&db, member, &client_id, scope).await;
    let first = protocol::issue_token(
        &db,
        &vault,
        ISSUER,
        &token_input(
            "authorization_code",
            &client_id,
            &secret,
            &code,
            &verifier,
            "",
        ),
        None,
    )
    .await
    .unwrap();
    let rt1 = first.refresh_token.unwrap();
    let rotated = protocol::issue_token(
        &db,
        &vault,
        ISSUER,
        &token_input("refresh_token", &client_id, &secret, "", "", &rt1),
        None,
    )
    .await
    .unwrap();
    let rt2 = rotated.refresh_token.unwrap();
    let grace = protocol::issue_token(
        &db,
        &vault,
        ISSUER,
        &token_input("refresh_token", &client_id, &secret, "", "", &rt1),
        None,
    )
    .await;
    assert!(
        grace.is_ok(),
        "a retry inside the grace window must not revoke the family"
    );
    assert!(
        protocol::issue_token(
            &db,
            &vault,
            ISSUER,
            &token_input("refresh_token", &client_id, &secret, "", "", &rt2),
            None,
        )
        .await
        .is_ok(),
        "the rotated token still works after the one grace retry"
    );
    assert!(
        protocol::issue_token(
            &db,
            &vault,
            ISSUER,
            &token_input("refresh_token", &client_id, &secret, "", "", &rt1),
            None,
        )
        .await
        .is_err(),
        "a rotated token can be retried only once"
    );
    assert!(
        protocol::issue_token(
            &db,
            &vault,
            ISSUER,
            &token_input("refresh_token", &client_id, &secret, "", "", &rt2),
            None,
        )
        .await
        .is_err(),
        "the second retry revokes the family"
    );

    let (code, verifier) = obtain_code(&db, member, &client_id, scope).await;
    let minted = protocol::issue_token(
        &db,
        &vault,
        ISSUER,
        &token_input(
            "authorization_code",
            &client_id,
            &secret,
            &code,
            &verifier,
            "",
        ),
        None,
    )
    .await
    .unwrap();
    let old = minted.refresh_token.unwrap();
    let spun = protocol::issue_token(
        &db,
        &vault,
        ISSUER,
        &token_input("refresh_token", &client_id, &secret, "", "", &old),
        None,
    )
    .await
    .unwrap();
    let successor = spun.refresh_token.unwrap();
    sqlx::query(
        "UPDATE oidc_refresh_tokens SET expires_at = NOW() - INTERVAL '1 second'
         WHERE token_hash = $1",
    )
    .bind(crypto::sha256(&old))
    .execute(&db)
    .await
    .unwrap();
    let expired = protocol::issue_token(
        &db,
        &vault,
        ISSUER,
        &token_input("refresh_token", &client_id, &secret, "", "", &old),
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(expired.description, "Refresh token has expired");
    assert!(
        protocol::issue_token(
            &db,
            &vault,
            ISSUER,
            &token_input("refresh_token", &client_id, &secret, "", "", &successor),
            None,
        )
        .await
        .is_ok(),
        "an expired rotated token does not revoke its successor"
    );

    let (code, verifier) = obtain_code(&db, member, &client_id, scope).await;
    let form = token_input(
        "authorization_code",
        &client_id,
        &secret,
        &code,
        &verifier,
        "",
    );
    let (left, right) = tokio::join!(
        protocol::issue_token(&db, &vault, ISSUER, &form, None),
        protocol::issue_token(&db, &vault, ISSUER, &form, None),
    );
    let wins = [left.is_ok(), right.is_ok()]
        .into_iter()
        .filter(|ok| *ok)
        .count();
    assert_eq!(wins, 1, "exactly one redemption of a code succeeds");

    let url = std::env::var("DATABASE_URL").unwrap();
    let tiny = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .unwrap();
    let (code, verifier) = obtain_code(&tiny, member, &client_id, scope).await;
    let exchanged = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        protocol::issue_token(
            &tiny,
            &vault,
            ISSUER,
            &token_input(
                "authorization_code",
                &client_id,
                &secret,
                &code,
                &verifier,
                "",
            ),
            None,
        ),
    )
    .await
    .expect("code exchange deadlocked: a second pool connection was taken inside the transaction");
    let hint = exchanged.unwrap().id_token;
    crypto::rotate(&db, &vault).await.unwrap();
    let logout = protocol::begin_logout(
        &db,
        ISSUER,
        &protocol::EndSessionInput {
            id_token_hint: hint.clone(),
            client_id: client_id.clone(),
            post_logout_redirect_uri: REDIRECT.into(),
            state: String::new(),
        },
        Some(member),
    )
    .await
    .unwrap();
    assert!(matches!(logout, protocol::EndSessionOutcome::Confirm(_)));
    let kid = jsonwebtoken::decode_header(&hint).unwrap().kid.unwrap();
    sqlx::query(
        "UPDATE oidc_signing_keys SET publish_until = NOW() - INTERVAL '1 minute' WHERE kid = $1",
    )
    .bind(&kid)
    .execute(&db)
    .await
    .unwrap();
    let rejected = protocol::begin_logout(
        &db,
        ISSUER,
        &protocol::EndSessionInput {
            id_token_hint: hint,
            client_id: client_id.clone(),
            post_logout_redirect_uri: REDIRECT.into(),
            state: String::new(),
        },
        Some(member),
    )
    .await;
    assert!(
        rejected.is_err(),
        "a hint signed by a key past publish_until is rejected"
    );

    sqlx::query("DELETE FROM oidc_clients WHERE id = $1 OR id = $2")
        .bind(created.client.id)
        .bind(open.client.id)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM accounts WHERE id = ANY($1)")
        .bind(vec![member, outsider, admin])
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM groups WHERE id = $1")
        .bind(group_id)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM states WHERE id = $1")
        .bind(state_id)
        .execute(&db)
        .await
        .unwrap();
}

#[tokio::test]
async fn vault_rotation_reseals_signing_keys() {
    let Some((db, _lock, old)) = connect().await else {
        eprintln!("DATABASE_URL not set; skipping");
        return;
    };
    crypto::ensure_signer(&db, &old).await.unwrap();
    let before: Vec<(String, i16, Vec<u8>, Vec<u8>)> =
        sqlx::query_as("SELECT kid, key_version, ciphertext, nonce FROM oidc_signing_keys")
            .fetch_all(&db)
            .await
            .unwrap();
    let both = TokenVault::from_env_str(
        "1:00000000000000000000000000000000000000000000000000000000000000aa,\
         2:00000000000000000000000000000000000000000000000000000000000000bb",
    )
    .unwrap();
    let moved = crypto::reseal_signing_keys(&db, &both).await.unwrap();
    assert!(moved >= 1, "keys sealed with version 1 move to version 2");
    crypto::ensure_signer(&db, &both)
        .await
        .expect("the active vault key opens them");
    let only_old = TokenVault::from_env_str(
        "1:00000000000000000000000000000000000000000000000000000000000000aa",
    )
    .unwrap();
    assert!(crypto::ensure_signer(&db, &only_old).await.is_err());
    for (kid, version, ciphertext, nonce) in before {
        sqlx::query(
            "UPDATE oidc_signing_keys SET key_version = $2, ciphertext = $3, nonce = $4 WHERE kid = $1",
        )
        .bind(kid)
        .bind(version)
        .bind(ciphertext)
        .bind(nonce)
        .execute(&db)
        .await
        .unwrap();
    }
    crypto::forget_jwks_cache();
}

#[tokio::test]
async fn read_api_scopes_and_revocation() {
    let Some((db, _lock, vault)) = connect().await else {
        eprintln!("DATABASE_URL not set; skipping");
        return;
    };
    let n = rand::random::<u32>();
    let state_slug = format!("read-demo-{n}");
    let group_slug = format!("read-group-{n}");
    let state_id: Uuid = sqlx::query_scalar(
        "INSERT INTO states (slug, name, priority)
         SELECT $1, 'Read State', COALESCE(MAX(priority), 0) + 1 FROM states
         RETURNING id",
    )
    .bind(&state_slug)
    .fetch_one(&db)
    .await
    .unwrap();
    let group_id: Uuid = sqlx::query_scalar(
        "INSERT INTO groups (slug, name, kind) VALUES ($1, 'Read Group', 'hidden') RETURNING id",
    )
    .bind(&group_slug)
    .fetch_one(&db)
    .await
    .unwrap();
    let member = Uuid::new_v4();
    let admin = Uuid::new_v4();
    for (id, state, superadmin) in [(member, Some(state_id), false), (admin, None, true)] {
        sqlx::query("INSERT INTO accounts (id, state_id, is_superadmin) VALUES ($1, $2, $3)")
            .bind(id)
            .bind(state)
            .bind(superadmin)
            .execute(&db)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO group_memberships (group_id, account_id) VALUES ($1, $2)")
        .bind(group_id)
        .bind(member)
        .execute(&db)
        .await
        .unwrap();
    let main_id = 2_160_000_000 + (n as i64 % 50_000_000);
    let alt_id = main_id + 1;
    let corp_id = 98_200_000 + (n as i64 % 1000);
    for (id, name, is_main) in [(main_id, "Read Main", true), (alt_id, "Read Alt", false)] {
        sqlx::query(
            "INSERT INTO characters (character_id, account_id, character_name, owner_hash, is_main, corporation_id)
             VALUES ($1, $2, $3, 'read-owner', $4, $5)",
        )
        .bind(id)
        .bind(member)
        .bind(name)
        .bind(is_main)
        .bind(corp_id)
        .execute(&db)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO eve_entity_names (id, category, name) VALUES ($1, 'corporation', 'Read Corp')
         ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name, category = EXCLUDED.category",
    )
    .bind(corp_id)
    .execute(&db)
    .await
    .unwrap();

    async fn make_client(
        db: &PgPool,
        admin: Uuid,
        state_id: Uuid,
        scope: &str,
    ) -> registry::Created {
        registry::create_client(
            db,
            admin,
            None,
            &ClientBody {
                name: format!("Read Demo {scope}"),
                kind: "confidential".into(),
                redirect_uris: vec![REDIRECT.into()],
                allowed_scopes: scope.split_whitespace().map(str::to_string).collect(),
                allow_refresh: false,
                enabled: true,
                rules: vec![RuleIn {
                    state_id: Some(state_id),
                    group_id: None,
                }],
                esi_categories: vec![],
                manifest_url: None,
                setup_uri: None,
                launch_url: None,
                in_menu: None,
            },
        )
        .await
        .unwrap()
    }
    async fn token_for(
        db: &PgPool,
        vault: &TokenVault,
        member: Uuid,
        client_id: &str,
        secret: &str,
        scope: &str,
    ) -> String {
        let (code, verifier) = obtain_code(db, member, client_id, scope).await;
        protocol::issue_token(
            db,
            vault,
            ISSUER,
            &token_input(
                "authorization_code",
                client_id,
                secret,
                &code,
                &verifier,
                "",
            ),
            None,
        )
        .await
        .unwrap()
        .access_token
    }

    // Full scopes: everything is released.
    let full = make_client(&db, admin, state_id, "openid profile groups characters").await;
    let full_id = full.client.client_id.clone();
    let full_secret = full.client_secret.clone().unwrap();
    let token = token_for(
        &db,
        &vault,
        member,
        &full_id,
        &full_secret,
        "openid profile groups characters",
    )
    .await;
    let grant = protocol::check_access_token(&db, &token).await.unwrap();
    assert_eq!(grant.account_id, member);
    let me = super::read_api::load_me(&db, &grant).await.unwrap();
    let main = me.main_character.expect("profile releases the main");
    assert_eq!((main.character_id, main.is_main), (main_id, true));
    assert_eq!(main.corporation.unwrap().name.as_deref(), Some("Read Corp"));
    assert_eq!(me.state.unwrap().unwrap().slug, state_slug);
    assert_eq!(me.groups.unwrap()[0].slug, group_slug);
    let chars = super::read_api::load_characters(&db, member, false)
        .await
        .unwrap();
    let ids: Vec<i64> = chars.iter().map(|c| c.character_id).collect();
    assert_eq!(ids, vec![main_id, alt_id], "main first, then the alt");

    // openid only: no character, State or groups in /me.
    let bare = make_client(&db, admin, state_id, "openid").await;
    let bare_secret = bare.client_secret.clone().unwrap();
    let bare_token = token_for(
        &db,
        &vault,
        member,
        &bare.client.client_id,
        &bare_secret,
        "openid",
    )
    .await;
    let bare_grant = protocol::check_access_token(&db, &bare_token)
        .await
        .unwrap();
    assert_eq!(bare_grant.scopes, vec!["openid".to_string()]);
    let bare_me = super::read_api::load_me(&db, &bare_grant).await.unwrap();
    assert!(
        bare_me.main_character.is_none() && bare_me.state.is_none() && bare_me.groups.is_none()
    );

    // A garbage token and a revoked token are both refused.
    assert!(
        protocol::check_access_token(&db, "svat_not-a-real-token")
            .await
            .is_err()
    );
    protocol::revoke_token(&db, &full_id, &full_secret, &token, "access_token", None)
        .await
        .unwrap();
    assert!(protocol::check_access_token(&db, &token).await.is_err());

    // Losing the State that the client's rule needs cuts off a live token.
    let live = token_for(
        &db,
        &vault,
        member,
        &full_id,
        &full_secret,
        "openid profile groups characters",
    )
    .await;
    assert!(protocol::check_access_token(&db, &live).await.is_ok());
    sqlx::query("UPDATE accounts SET state_id = NULL WHERE id = $1")
        .bind(member)
        .execute(&db)
        .await
        .unwrap();
    assert!(protocol::check_access_token(&db, &live).await.is_err());

    sqlx::query("DELETE FROM oidc_clients WHERE client_id = ANY($1)")
        .bind(vec![full_id, bare.client.client_id])
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM accounts WHERE id = ANY($1)")
        .bind(vec![member, admin])
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM groups WHERE id = $1")
        .bind(group_id)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM states WHERE id = $1")
        .bind(state_id)
        .execute(&db)
        .await
        .unwrap();
}

/// Unknown read API paths answer a JSON 404 with no-store and CORS, whatever the method;
/// known paths with the wrong method stay 405.
#[tokio::test]
async fn read_api_unknown_paths_are_json_404() {
    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode, header};
    use tower::ServiceExt;

    let Some((db, _lock, vault)) = connect().await else {
        eprintln!("DATABASE_URL not set; skipping");
        return;
    };
    let state = crate::emergency::tests::test_state(db, vault, "http://127.0.0.1:9".into()).await;
    let app = super::read_router().with_state(state);
    let send = |method: &'static str, path: &'static str| {
        let app = app.clone();
        async move {
            app.oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
        }
    };
    for (method, path) in [
        ("GET", "/ext"),
        ("GET", "/ext/"),
        ("GET", "/ext/v1/users"),
        ("GET", "/ext/v1/me/wallet"),
        ("GET", "/ext/v1/me/%2e%2e/admin/users"),
        ("POST", "/ext/v2/me"),
    ] {
        let res = send(method, path).await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND, "{method} {path}");
        assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(res.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
        let body = to_bytes(res.into_body(), 1 << 16).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["error"], "not_found", "{method} {path}");
    }
    let res = send("POST", "/ext/v1/me").await;
    assert_eq!(res.status(), StatusCode::METHOD_NOT_ALLOWED);
}
