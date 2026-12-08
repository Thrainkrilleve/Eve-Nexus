// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! `core-api admin …`: the local install account's commands, run on the server
//! (`docker compose exec sovrel core-api admin <command>`). Shell access to the install is the
//! proof for each of them; each writes the audit log with no actor and `"via": "cli"`.
//!
//! - `init`: create the account (username, password, authenticator app, recovery codes).
//! - `status`: what exists, without secrets.
//! - `disable` / `enable`: the off switch. `enable` asks for an authenticator code first.
//! - `password`: set a new password.
//! - `reset-mfa`: remove every factor, set up a new authenticator app and new recovery codes.
//! - `recovery-codes`: a new set of recovery codes; the old ones stop working.
//!
//! Passwords are read from the terminal without echo, never from an argument or the
//! environment.

use crate::{local_admin, mfa, vault::TokenVault};
use chrono::Utc;
use rand::Rng;
use serde_json::json;
use sqlx::{PgConnection, PgPool};
use std::io::{BufRead, Write};
use uuid::Uuid;
use zeroize::Zeroizing;

const USAGE: &str =
    "usage: core-api admin <init|status|disable|enable|password|reset-mfa|recovery-codes>

The local admin account signs in at <PUBLIC_URL>/admin-login when EVE sign-in is down or no
EVE superadmin can sign in. See docs/wiki/Operations.md (Local admin account).";

pub async fn run(args: &[String]) -> i32 {
    dotenvy::dotenv().ok();
    let Some(command) = args.first().map(String::as_str) else {
        eprintln!("{USAGE}");
        return 2;
    };
    let ctx = match Ctx::connect().await {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let result = match command {
        "init" => init(&ctx).await,
        "status" => status(&ctx).await,
        "disable" => disable(&ctx).await,
        "enable" => enable(&ctx).await,
        "password" => password(&ctx).await,
        "reset-mfa" => reset_mfa(&ctx).await,
        "recovery-codes" => recovery_codes(&ctx).await,
        _ => {
            eprintln!("{USAGE}");
            return 2;
        }
    };
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

struct Ctx {
    db: PgPool,
    vault: TokenVault,
    public_url: String,
}

impl Ctx {
    async fn connect() -> Result<Ctx, String> {
        // The schema owner when there is one, like migrations.
        let url = std::env::var("DATABASE_MIGRATE_URL")
            .or_else(|_| std::env::var("DATABASE_URL"))
            .map_err(|_| "DATABASE_URL is not set".to_string())?;
        let db = PgPool::connect(&url)
            .await
            .map_err(|e| format!("can't reach the database: {e}"))?;
        let keys = std::env::var("VAULT_MASTER_KEYS")
            .map_err(|_| "VAULT_MASTER_KEYS is not set".to_string())?;
        let vault = TokenVault::from_env_str(&keys).map_err(|e| format!("vault: {e:?}"))?;
        Ok(Ctx {
            db,
            vault,
            public_url: std::env::var("PUBLIC_URL").unwrap_or_default(),
        })
    }
}

fn db_err(e: sqlx::Error) -> String {
    format!("database error: {e}")
}

fn ask(prompt: &str) -> Result<String, String> {
    print!("{prompt}");
    std::io::stdout().flush().ok();
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|e| format!("can't read the answer: {e}"))?;
    Ok(line.trim().to_string())
}

fn ask_secret(prompt: &str) -> Result<Zeroizing<String>, String> {
    // Piped input (a setup script): read the line from stdin, nothing to hide on screen.
    if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        print!("{prompt}");
        std::io::stdout().flush().ok();
        let mut line = Zeroizing::new(String::new());
        std::io::stdin()
            .lock()
            .read_line(&mut line)
            .map_err(|e| format!("can't read the password: {e}"))?;
        let trimmed = line.trim_end_matches(['\r', '\n']).len();
        line.truncate(trimmed);
        return Ok(line);
    }
    rpassword::prompt_password(prompt)
        .map(Zeroizing::new)
        .map_err(|e| {
            format!(
                "can't read the password ({e}); run this in a terminal, with `docker compose exec`"
            )
        })
}

fn new_password(username: &str) -> Result<Zeroizing<String>, String> {
    loop {
        let first = ask_secret(&format!(
            "Password (at least {} characters, not shown): ",
            local_admin::MIN_PASSWORD
        ))?;
        if let Some(problem) = local_admin::password_problem(username, &first) {
            println!("{problem}");
            continue;
        }
        let again = ask_secret("The same password again: ")?;
        if *first != *again {
            println!("They didn't match. Try again.");
            continue;
        }
        return Ok(first);
    }
}

/// The local account, if one exists: (account id, username, enabled).
async fn existing(db: &PgPool) -> Result<Option<(Uuid, String, bool)>, String> {
    sqlx::query_as("SELECT account_id, username, enabled FROM local_admins LIMIT 1")
        .fetch_optional(db)
        .await
        .map_err(db_err)
}

async fn need_existing(db: &PgPool) -> Result<(Uuid, String, bool), String> {
    existing(db).await?.ok_or_else(|| {
        "There is no local admin account. Create one with `core-api admin init`.".into()
    })
}

async fn audit(
    conn: &mut PgConnection,
    account: Uuid,
    action: &str,
    extra: serde_json::Value,
) -> Result<(), String> {
    let mut meta = json!({ "via": "cli" });
    if let (Some(m), serde_json::Value::Object(extra)) = (meta.as_object_mut(), extra) {
        m.extend(extra);
    }
    sqlx::query(
        "INSERT INTO audit_logs (actor_account_id, action, target_type, target_id, metadata)
         VALUES (NULL, $1, 'account', $2, $3)",
    )
    .bind(action)
    .bind(account.to_string())
    .bind(meta)
    .execute(conn)
    .await
    .map_err(db_err)?;
    Ok(())
}

/// Passkeys and the authenticator app need https, except on this machine during development.
fn check_public_url(url: &str) -> Result<(), String> {
    let parsed =
        url::Url::parse(url).map_err(|_| "PUBLIC_URL is not set or not a URL".to_string())?;
    if parsed.scheme() == "https" {
        return Ok(());
    }
    if matches!(parsed.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")) {
        println!(
            "Note: PUBLIC_URL is plain http on this machine. That's for development only; \
             a real install needs https."
        );
        return Ok(());
    }
    Err("PUBLIC_URL must be https (or http://localhost during development).".into())
}

/// Sets up a new authenticator app for `account` in `tx`: shows the secret, checks one code.
async fn enroll_totp(
    ctx: &Ctx,
    tx: &mut PgConnection,
    account: Uuid,
    label: &str,
) -> Result<(), String> {
    let mut secret = Zeroizing::new([0u8; 20]);
    rand::rng().fill_bytes(&mut secret[..]);
    let encoded = mfa::base32(&secret[..]);
    let uri = format!(
        "otpauth://totp/{}:{}?secret={encoded}&issuer={}&algorithm=SHA1&digits=6&period={}",
        mfa::percent(mfa::ISSUER),
        mfa::percent(label),
        mfa::percent(mfa::ISSUER),
        mfa::TOTP_STEP,
    );
    println!();
    println!("Add this account to an authenticator app (scan the code, or type the key):");
    if let Ok(qr) = qrcode::QrCode::new(uri.as_bytes()) {
        println!(
            "{}",
            qr.render::<qrcode::render::unicode::Dense1x2>()
                .quiet_zone(true)
                .build()
        );
    }
    println!("Key:  {encoded}");
    println!("Link: {uri}");
    println!();
    let step = loop {
        let code = ask("The 6-digit code the app shows now: ")?;
        match mfa::check_totp(&secret[..], &code, Utc::now().timestamp(), 0) {
            Some(step) => break step,
            None => {
                println!("That code didn't match. Check the phone's clock and try the next one.")
            }
        }
    };
    let sealed = ctx
        .vault
        .encrypt_bytes(&secret[..], &mfa::totp_aad(account))
        .map_err(|e| format!("secret not sealed: {e:?}"))?;
    sqlx::query(
        "INSERT INTO mfa_totp (account_id, key_version, encrypted_secret, nonce, confirmed_at, last_step)
         VALUES ($1, $2, $3, $4, NOW(), $5)",
    )
    .bind(account)
    .bind(sealed.key_version)
    .bind(&sealed.ciphertext)
    .bind(&sealed.nonce)
    .bind(step)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

fn print_codes(codes: &[String]) {
    println!();
    println!("Recovery codes. Each works once, instead of the authenticator app. Store them");
    println!("somewhere safe now (a password manager); they are not shown again:");
    println!();
    for c in codes {
        println!("    {c}");
    }
    println!();
}

async fn init(ctx: &Ctx) -> Result<(), String> {
    if let Some((_, name, enabled)) = existing(&ctx.db).await? {
        return Err(format!(
            "A local admin account already exists ({name}, {}). There is one per install: \
             use `core-api admin status`, `password`, `reset-mfa` or `enable`.",
            if enabled { "enabled" } else { "disabled" }
        ));
    }
    check_public_url(&ctx.public_url)?;
    println!("Creating the local admin account. It's a superadmin that signs in without EVE,");
    println!("for when EVE sign-in is down or no EVE superadmin can sign in.");
    println!();
    let username = loop {
        let u = ask("Username (3-32 lowercase letters, digits, . _ -; not \"admin\"): ")?
            .to_ascii_lowercase();
        if local_admin::valid_username(&u) {
            break u;
        }
        println!("That username isn't allowed.");
    };
    let password = new_password(&username)?;
    let hash = {
        let p = password.clone();
        tokio::task::spawn_blocking(move || local_admin::hash_password(&p))
            .await
            .map_err(|e| e.to_string())??
    };
    let mut tx = ctx.db.begin().await.map_err(db_err)?;
    let account: Uuid = sqlx::query_scalar(
        "INSERT INTO accounts (kind, is_superadmin) VALUES ('local', TRUE) RETURNING id",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(db_err)?;
    sqlx::query(
        "INSERT INTO local_admins (account_id, username, password_hash, enabled)
         VALUES ($1, $2, $3, TRUE)",
    )
    .bind(account)
    .bind(&username)
    .bind(&hash)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    enroll_totp(ctx, &mut tx, account, &username).await?;
    let codes = local_admin::replace_recovery_codes(&mut tx, account)
        .await
        .map_err(db_err)?;
    audit(
        &mut tx,
        account,
        "local_admin.created",
        json!({ "username": username }),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    print_codes(&codes);
    println!(
        "Done. Sign in at {}/admin-login with {username}, the password and a code. Add a passkey",
        ctx.public_url.trim_end_matches('/')
    );
    println!("under Security there: actions like the tunnel or emergency revoke need one.");
    Ok(())
}

async fn status(ctx: &Ctx) -> Result<(), String> {
    let Some((account, name, enabled)) = existing(&ctx.db).await? else {
        println!("No local admin account. Create one with `core-api admin init`.");
        return Ok(());
    };
    let (keys, totp, codes, last): (i64, bool, i64, Option<chrono::DateTime<Utc>>) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM mfa_webauthn_credentials WHERE account_id = $1),
                EXISTS (SELECT 1 FROM mfa_totp WHERE account_id = $1 AND confirmed_at IS NOT NULL),
                (SELECT COUNT(*) FROM local_admin_recovery_codes WHERE account_id = $1 AND used_at IS NULL),
                (SELECT last_login_at FROM accounts WHERE id = $1)",
    )
    .bind(account)
    .fetch_one(&ctx.db)
    .await
    .map_err(db_err)?;
    println!("Local admin account: {name}");
    println!("  {}", if enabled { "enabled" } else { "disabled" });
    println!(
        "  passkeys: {keys}, authenticator app: {}",
        if totp { "yes" } else { "no" }
    );
    println!("  unused recovery codes: {codes}");
    println!(
        "  last sign-in: {}",
        last.map(|t| t.to_rfc3339())
            .unwrap_or_else(|| "never".into())
    );
    Ok(())
}

async fn disable(ctx: &Ctx) -> Result<(), String> {
    let (account, name, enabled) = need_existing(&ctx.db).await?;
    if !enabled {
        println!("{name} is already disabled.");
        return Ok(());
    }
    let mut tx = ctx.db.begin().await.map_err(db_err)?;
    sqlx::query(
        "UPDATE local_admins SET enabled = FALSE, disabled_at = NOW() WHERE account_id = $1",
    )
    .bind(account)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    sqlx::query("DELETE FROM sessions WHERE account_id = $1")
        .bind(account)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    audit(&mut tx, account, "local_admin.disabled", json!({})).await?;
    tx.commit().await.map_err(db_err)?;
    println!("Disabled {name}. It can't sign in, and its sessions have ended.");
    Ok(())
}

/// Asks for a code from the account's authenticator app; true when it matched.
async fn confirm_code(ctx: &Ctx, tx: &mut PgConnection, account: Uuid) -> Result<bool, String> {
    let row: Option<(i16, Vec<u8>, Vec<u8>, i64)> = sqlx::query_as(
        "SELECT key_version, encrypted_secret, nonce, last_step FROM mfa_totp
         WHERE account_id = $1 AND confirmed_at IS NOT NULL FOR UPDATE",
    )
    .bind(account)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?;
    let Some((version, ciphertext, nonce, last_step)) = row else {
        return Err(
            "The account has no authenticator app. Use `core-api admin reset-mfa` to set one up."
                .into(),
        );
    };
    let secret = ctx
        .vault
        .decrypt_bytes(version, &ciphertext, &nonce, &mfa::totp_aad(account))
        .map_err(|e| format!("secret not unsealed: {e:?}"))?;
    let code = ask("A code from the account's authenticator app: ")?;
    let Some(step) = mfa::check_totp(&secret, &code, Utc::now().timestamp(), last_step) else {
        return Ok(false);
    };
    sqlx::query("UPDATE mfa_totp SET last_step = $2 WHERE account_id = $1")
        .bind(account)
        .bind(step)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    Ok(true)
}

async fn enable(ctx: &Ctx) -> Result<(), String> {
    let (account, name, enabled) = need_existing(&ctx.db).await?;
    if enabled {
        println!("{name} is already enabled.");
        return Ok(());
    }
    let mut tx = ctx.db.begin().await.map_err(db_err)?;
    if !confirm_code(ctx, &mut tx, account).await? {
        return Err("That code didn't match; the account stays disabled.".into());
    }
    sqlx::query("UPDATE local_admins SET enabled = TRUE, disabled_at = NULL WHERE account_id = $1")
        .bind(account)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    audit(&mut tx, account, "local_admin.enabled", json!({})).await?;
    tx.commit().await.map_err(db_err)?;
    println!("Enabled {name}.");
    Ok(())
}

async fn password(ctx: &Ctx) -> Result<(), String> {
    let (account, name, _) = need_existing(&ctx.db).await?;
    let password = new_password(&name)?;
    let hash = tokio::task::spawn_blocking(move || local_admin::hash_password(&password))
        .await
        .map_err(|e| e.to_string())??;
    let mut tx = ctx.db.begin().await.map_err(db_err)?;
    sqlx::query("UPDATE local_admins SET password_hash = $2 WHERE account_id = $1")
        .bind(account)
        .bind(&hash)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    sqlx::query("DELETE FROM sessions WHERE account_id = $1")
        .bind(account)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    audit(&mut tx, account, "local_admin.password_changed", json!({})).await?;
    tx.commit().await.map_err(db_err)?;
    println!("New password set for {name}. Its sessions have ended.");
    Ok(())
}

async fn reset_mfa(ctx: &Ctx) -> Result<(), String> {
    let (account, name, _) = need_existing(&ctx.db).await?;
    println!("This removes every passkey and the authenticator app from {name}, and replaces");
    println!("its recovery codes. Its sessions end.");
    if ask("Type the username to go on: ")? != name {
        return Err("Nothing changed.".into());
    }
    let mut tx = ctx.db.begin().await.map_err(db_err)?;
    for sql in [
        "DELETE FROM mfa_webauthn_credentials WHERE account_id = $1",
        "DELETE FROM mfa_totp WHERE account_id = $1",
        "DELETE FROM mfa_challenges WHERE account_id = $1",
        "DELETE FROM mfa_failures WHERE account_id = $1",
        "DELETE FROM sessions WHERE account_id = $1",
    ] {
        sqlx::query(sql)
            .bind(account)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
    }
    enroll_totp(ctx, &mut tx, account, &name).await?;
    let codes = local_admin::replace_recovery_codes(&mut tx, account)
        .await
        .map_err(db_err)?;
    audit(&mut tx, account, "local_admin.mfa_reset", json!({})).await?;
    tx.commit().await.map_err(db_err)?;
    print_codes(&codes);
    println!("Done. Add a passkey again under Security after signing in.");
    Ok(())
}

async fn recovery_codes(ctx: &Ctx) -> Result<(), String> {
    let (account, name, _) = need_existing(&ctx.db).await?;
    let mut tx = ctx.db.begin().await.map_err(db_err)?;
    let codes = local_admin::replace_recovery_codes(&mut tx, account)
        .await
        .map_err(db_err)?;
    audit(
        &mut tx,
        account,
        "local_admin.recovery_codes",
        json!({ "count": codes.len() }),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    println!("New recovery codes for {name}; the old ones no longer work.");
    print_codes(&codes);
    Ok(())
}
