// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Authorisation, blacklist sign-in, HR claims, redaction and retention after consent changes.
//! Runs when DATABASE_URL is set. Names and IDs are made up.

use super::{
    api::{apply_hr_review, report_access},
    blacklist::{self, redact, viewer_restriction},
    purge,
};
use crate::{
    account::{access, blacklist_protected},
    session::CurrentAccount,
};
use axum::http::StatusCode;
use sqlx::PgPool;
use std::collections::HashSet;
use uuid::Uuid;

async fn db() -> Option<(PgPool, sqlx::PgConnection)> {
    let url = std::env::var("DATABASE_URL").ok()?;
    let lock = crate::exclusive_db_test(&url).await;
    let db = PgPool::connect(&url).await.expect("connect DATABASE_URL");
    sqlx::migrate!("../../migrations")
        .run(&db)
        .await
        .expect("apply migrations");
    Some((db, lock))
}

fn viewer(id: Uuid, superadmin: bool, perms: &[&str]) -> CurrentAccount {
    CurrentAccount {
        account_id: id,
        state_id: None,
        is_superadmin: superadmin,
        permissions: perms
            .iter()
            .map(|p| (*p).to_string())
            .collect::<HashSet<_>>(),
        authenticated_at: chrono::Utc::now(),
        session_id: Uuid::nil(),
        mfa_at: None,
        mfa_method: None,
        local: false,
        recovery: false,
        guest: false,
    }
}

async fn account(db: &PgPool, superadmin: bool) -> Uuid {
    sqlx::query_scalar("INSERT INTO accounts (is_superadmin) VALUES ($1) RETURNING id")
        .bind(superadmin)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn character(db: &PgPool, id: i64, account: Uuid, name: &str, corp: i64, main: bool) {
    sqlx::query(
        "INSERT INTO characters (character_id, account_id, character_name, owner_hash, is_main, corporation_id)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(account)
    .bind(name)
    .bind(format!("hash-{id}"))
    .bind(main)
    .bind(corp)
    .execute(db)
    .await
    .unwrap();
}

#[tokio::test]
async fn blacklist_blocks_sign_in_alts_and_sessions() {
    let Some((db, _lock)) = db().await else {
        eprintln!("DATABASE_URL not set; skipping");
        return;
    };
    let corp = 98_700_000 + (rand::random::<u16>() as i64);
    let main_id = 2_110_000_000 + rand::random::<u32>() as i64;
    let alt_id = main_id + 1;
    let acc = account(&db, false).await;
    character(&db, main_id, acc, "Demo Blocked", corp, true).await;
    character(&db, alt_id, acc, "Demo Blocked Alt", corp, false).await;
    sqlx::query(
        "INSERT INTO esi_tokens (character_id, encrypted_refresh_token, nonce, granted_scopes, status)
         VALUES ($1, decode('aa', 'hex'), decode('bb', 'hex'), '{publicData}', 'valid')",
    )
    .bind(main_id)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO sessions (account_id, token_hash, expires_at) VALUES ($1, $2, NOW() + INTERVAL '1 day')",
    )
    .bind(acc)
    .bind(vec![1u8, 2, 3, 4])
    .execute(&db)
    .await
    .unwrap();

    let actor = account(&db, false).await;
    let mut tx = db.begin().await.unwrap();
    let added = blacklist::blacklist_account(&mut tx, acc, "Demo Officer", actor, "test reason", 0)
        .await
        .unwrap();
    assert!(added >= 2, "one entry per character, got {added}");
    assert!(
        blacklist::character_blocked(&mut tx, main_id, &format!("hash-{main_id}"))
            .await
            .unwrap()
    );
    assert!(
        blacklist::character_blocked(&mut tx, alt_id, &format!("hash-{alt_id}"))
            .await
            .unwrap(),
        "an alt of a blacklisted account is blocked"
    );
    // Sold on: a new owner hash does not match the stored entry or the character row.
    assert!(
        !blacklist::character_blocked(&mut tx, main_id, "new-owner")
            .await
            .unwrap(),
        "a transferred character is not blocked by the old entry"
    );
    tx.commit().await.unwrap();

    let sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sessions WHERE account_id = $1")
        .bind(acc)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(sessions, 0, "blacklisting ends sessions");
    let (active, flagged): (bool, bool) =
        sqlx::query_as("SELECT is_active, blacklisted_at IS NOT NULL FROM accounts WHERE id = $1")
            .bind(acc)
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(active, "blacklist uses blacklisted_at, not is_active");
    assert!(flagged);
    let status: String =
        sqlx::query_scalar("SELECT status::text FROM esi_tokens WHERE character_id = $1")
            .bind(main_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(status, "revoked");

    let mut tx = db.begin().await.unwrap();
    blacklist::lift_account(&mut tx, acc).await.unwrap();
    assert!(
        !blacklist::character_blocked(&mut tx, main_id, &format!("hash-{main_id}"))
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();

    sqlx::query("DELETE FROM accounts WHERE id = ANY($1)")
        .bind(vec![acc, actor])
        .execute(&db)
        .await
        .unwrap();
}

#[tokio::test]
async fn hr_claim_is_single_flight_and_only_the_claimer_decides() {
    let Some((db, _lock)) = db().await else {
        eprintln!("DATABASE_URL not set; skipping");
        return;
    };
    let applicant = account(&db, false).await;
    let a = account(&db, false).await;
    let b = account(&db, false).await;
    let member_state: Uuid = sqlx::query_scalar(
        "INSERT INTO states (slug, name, priority, is_default) VALUES ($1, 'Demo Member', $2, FALSE) RETURNING id",
    )
    .bind(format!("demo-member-{}", &applicant.to_string()[..8]))
    .bind(50_000 + (rand::random::<i32>() % 10_000))
    .fetch_one(&db)
    .await
    .unwrap();
    let not_applicant = account(&db, false).await;
    sqlx::query("UPDATE accounts SET state_id = $2 WHERE id = $1")
        .bind(not_applicant)
        .bind(member_state)
        .execute(&db)
        .await
        .unwrap();

    let hr_a = viewer(a, false, &["hr.applications.act"]);
    let hr_b = viewer(b, false, &["hr.applications.act"]);
    apply_hr_review(&db, &hr_a, None, applicant, "claim", None)
        .await
        .unwrap();
    let second = apply_hr_review(&db, &hr_b, None, applicant, "claim", None).await;
    assert!(second.is_err(), "a second claim is rejected");
    let approve = apply_hr_review(&db, &hr_b, None, applicant, "approve", Some("no")).await;
    assert!(approve.is_err(), "only the claimer can approve");
    apply_hr_review(&db, &hr_a, None, applicant, "release", None)
        .await
        .unwrap();
    let after = apply_hr_review(&db, &hr_a, None, applicant, "approve", None).await;
    assert!(after.is_err(), "approve after release is rejected");
    let wrong = apply_hr_review(&db, &hr_a, None, not_applicant, "claim", None).await;
    assert!(wrong.is_err(), "a member is not an applicant");

    let events: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM hr_review_events WHERE account_id = $1")
            .bind(applicant)
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(events >= 2, "claim and release are both kept, got {events}");

    sqlx::query("DELETE FROM accounts WHERE id = ANY($1)")
        .bind(vec![applicant, a, b, not_applicant])
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM states WHERE id = $1")
        .bind(member_state)
        .execute(&db)
        .await
        .unwrap();
}

#[tokio::test]
async fn switching_off_keeps_findings_until_retention() {
    let Some((db, _lock)) = db().await else {
        eprintln!("DATABASE_URL not set; skipping");
        return;
    };
    let corp = 98_710_000 + (rand::random::<u16>() as i64);
    let cid = 2_120_000_000 + rand::random::<u32>() as i64;
    let acc = account(&db, false).await;
    character(&db, cid, acc, "Demo Withdraw", corp, true).await;
    sqlx::query(
        "INSERT INTO esi_tokens (character_id, encrypted_refresh_token, nonce, granted_scopes, status)
         VALUES ($1, decode('aa', 'hex'), decode('bb', 'hex'), '{esi-wallet.read_character_wallet.v1}', 'valid')",
    )
    .bind(cid)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO reporter_findings (account_id, character_id, check_name, subject_id, severity, evidence, dedup_key)
         VALUES ($1, $2, 'isk_with_unregistered', $3, 10, '{}', $4)",
    )
    .bind(acc)
    .bind(cid)
    .bind(cid + 9)
    .bind(format!("purge-{cid}"))
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO reporter_lookups (character_id, name) VALUES ($1, 'Demo Outsider')")
        .bind(cid + 9)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO reporter_alerts_sent (key, account_id, pattern_key, text) VALUES ($1, $2, 'undisclosed-alt', 'secret sentence')",
    )
    .bind(format!("alert-{cid}"))
    .bind(acc)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO reporter_summaries (account_id, high) VALUES ($1, 1)")
        .bind(acc)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO scope_restrictions (character_id, category) VALUES ($1, 'wallet')")
        .bind(cid)
        .execute(&db)
        .await
        .unwrap();

    // Switching off doesn't delete what was already found: the runner keeps it...
    let frozen = purge::withdrawn_checks(&db, acc).await.unwrap();
    assert!(frozen.contains(&"isk_with_unregistered"));
    assert!(!frozen.contains(&"hostile_mail"), "mail is still shared");
    let count = |db: PgPool| async move {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM reporter_findings WHERE account_id = $1")
            .bind(acc)
            .fetch_one(&db)
            .await
            .unwrap()
    };
    let config = super::Config::default();
    purge::purge_expired(&db, &config).await.unwrap();
    assert_eq!(count(db.clone()).await, 1, "kept while inside retention");
    let text: String =
        sqlx::query_scalar("SELECT text FROM reporter_alerts_sent WHERE account_id = $1")
            .bind(acc)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(text, "secret sentence", "alert text is kept with it");

    // ...and retention removes it, with the rows that only described it.
    sqlx::query(
        "UPDATE reporter_findings SET last_seen = NOW() - make_interval(days => $2)
         WHERE account_id = $1",
    )
    .bind(acc)
    .bind(config.retention() as i32 + 1)
    .execute(&db)
    .await
    .unwrap();
    purge::purge_expired(&db, &config).await.unwrap();
    assert_eq!(count(db.clone()).await, 0, "expired after retention");
    let alerts: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM reporter_alerts_sent WHERE account_id = $1")
            .bind(acc)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(alerts, 0, "alert rows with nothing left to report go too");
    let lookups: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM reporter_lookups WHERE character_id = $1")
            .bind(cid + 9)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(lookups, 0, "a lookup no finding cites is deleted");

    sqlx::query("DELETE FROM accounts WHERE id = $1")
        .bind(acc)
        .execute(&db)
        .await
        .unwrap();
}

#[tokio::test]
async fn report_access_matrix_and_redaction_levels() {
    let Some((db, _lock)) = db().await else {
        eprintln!("DATABASE_URL not set; skipping");
        return;
    };
    let level0 = viewer(Uuid::new_v4(), false, &[]);
    let level1 = viewer(Uuid::new_v4(), false, &["blacklist.view_restricted"]);
    let level2 = viewer(Uuid::new_v4(), false, &["blacklist.view_ultra_restricted"]);
    assert_eq!(viewer_restriction(&level0), 0);
    assert_eq!(viewer_restriction(&level1), 1);
    assert_eq!(viewer_restriction(&level2), 2);
    let entry = blacklist::Entry {
        id: 1,
        source: "sovrel".into(),
        entity_id: Some(1),
        entity_type: "character".into(),
        name: "Demo".into(),
        main_name: String::new(),
        reason: "secret".into(),
        added_by: "Officer".into(),
        added_on: String::new(),
        verification: "check".into(),
        restriction: 2,
        account_id: None,
    };
    assert!(redact(entry.clone(), 0).reason.is_empty());
    assert!(redact(entry.clone(), 1).reason.is_empty());
    assert_eq!(redact(entry, 2).reason, "secret");

    let has_root: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM org_units WHERE parent_id IS NULL)")
            .fetch_one(&db)
            .await
            .unwrap();
    if has_root {
        eprintln!("org root already exists; skipping the rank matrix");
        return;
    }

    let corp = 98_720_000 + (rand::random::<u16>() as i64);
    let base = 2_130_000_000 + rand::random::<u32>() as i64;
    let ceo = account(&db, false).await;
    let director = account(&db, false).await;
    let member = account(&db, false).await;
    let hr = account(&db, false).await;
    let admin = account(&db, true).await;
    character(&db, base, ceo, "Demo Ceo", corp, true).await;
    character(&db, base + 1, director, "Demo Director", corp, true).await;
    character(&db, base + 2, member, "Demo Member", corp, true).await;
    character(&db, base + 3, hr, "Demo Hr", corp, true).await;
    character(&db, base + 4, admin, "Demo Admin", corp, true).await;
    sqlx::query(
        "INSERT INTO eve_corporation_info (corporation_id, name, ceo_id) VALUES ($1, 'Demo Home Corp', $2)",
    )
    .bind(corp)
    .bind(base)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO character_corp_roles (character_id, corporation_id, roles, synced_at)
         VALUES ($1, $2, '{Director}', NOW())",
    )
    .bind(base + 1)
    .bind(corp)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO org_units (kind, eve_id, name, slug) VALUES ('corporation', $1, 'Demo Home Corp', $2)",
    )
    .bind(corp)
    .bind(format!("corp-{corp}"))
    .execute(&db)
    .await
    .unwrap();

    let missing = report_access(&db, &viewer(ceo, false, &[]), Uuid::new_v4()).await;
    let denied = report_access(&db, &viewer(director, false, &[]), ceo).await;
    assert_eq!(
        missing.unwrap_err().1,
        denied.unwrap_err().1,
        "a missing account and a report above you share one 404 body"
    );
    assert!(
        report_access(&db, &viewer(ceo, false, &[]), member)
            .await
            .is_ok()
    );
    assert!(
        report_access(&db, &viewer(ceo, false, &[]), director)
            .await
            .is_ok()
    );
    assert!(
        report_access(&db, &viewer(director, false, &[]), member)
            .await
            .is_ok()
    );
    assert!(
        report_access(&db, &viewer(director, false, &[]), ceo)
            .await
            .is_err()
    );
    assert!(
        report_access(&db, &viewer(member, false, &[]), director)
            .await
            .is_err()
    );
    assert!(
        report_access(&db, &viewer(hr, false, &["hr.audit.view"]), ceo)
            .await
            .is_ok()
    );
    assert!(
        report_access(&db, &viewer(hr, false, &["hr.audit.view"]), admin)
            .await
            .is_err()
    );
    assert!(
        report_access(&db, &viewer(admin, true, &[]), hr)
            .await
            .is_ok()
    );
    assert!(
        report_access(&db, &viewer(ceo, false, &[]), ceo)
            .await
            .is_err()
    );

    let ceo_post = crate::account::best_post(&db, ceo).await.unwrap().unwrap();
    let director_post = crate::account::best_post(&db, director)
        .await
        .unwrap()
        .unwrap();
    assert!(blacklist_protected(Some(director_post), Some(ceo_post)));
    assert!(!blacklist_protected(
        Some(ceo_post),
        crate::account::best_post(&db, member).await.unwrap()
    ));
    sqlx::query("DELETE FROM org_units WHERE eve_id = $1")
        .bind(corp)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM eve_corporation_info WHERE corporation_id = $1")
        .bind(corp)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM accounts WHERE id = ANY($1)")
        .bind(vec![ceo, director, member, hr, admin])
        .execute(&db)
        .await
        .unwrap();
}

#[tokio::test]
async fn account_access_uses_the_report_rank_rule() {
    let Some((db, _lock)) = db().await else {
        eprintln!("DATABASE_URL not set; skipping");
        return;
    };
    let has_root: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM org_units WHERE parent_id IS NULL)")
            .fetch_one(&db)
            .await
            .unwrap();
    if has_root {
        eprintln!("org root already exists; skipping the account rank matrix");
        return;
    }

    let corp = 98_730_000 + (rand::random::<u16>() as i64);
    let base = 2_150_000_000 + rand::random::<u32>() as i64;
    let ceo = account(&db, false).await;
    let director = account(&db, false).await;
    let peer = account(&db, false).await;
    let member = account(&db, false).await;
    let admin = account(&db, true).await;
    let admin_director = account(&db, true).await;
    character(&db, base, ceo, "Rank Ceo", corp, true).await;
    character(&db, base + 1, director, "Rank Director", corp, true).await;
    character(&db, base + 2, peer, "Rank Peer", corp, true).await;
    character(&db, base + 3, member, "Rank Member", corp, true).await;
    character(&db, base + 4, admin, "Rank Admin", corp, true).await;
    character(
        &db,
        base + 5,
        admin_director,
        "Rank Admin Director",
        corp,
        true,
    )
    .await;
    sqlx::query(
        "INSERT INTO eve_corporation_info (corporation_id, name, ceo_id) VALUES ($1, 'Rank Corp', $2)",
    )
    .bind(corp)
    .bind(base)
    .execute(&db)
    .await
    .unwrap();
    for id in [base + 1, base + 2, base + 5] {
        sqlx::query(
            "INSERT INTO character_corp_roles (character_id, corporation_id, roles, synced_at)
             VALUES ($1, $2, '{Director}', NOW())",
        )
        .bind(id)
        .bind(corp)
        .execute(&db)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO org_units (kind, eve_id, name, slug) VALUES ('corporation', $1, 'Rank Corp', $2)",
    )
    .bind(corp)
    .bind(format!("rank-corp-{corp}"))
    .execute(&db)
    .await
    .unwrap();

    let director_v = viewer(director, false, &[]);
    let ceo_v = viewer(ceo, false, &[]);
    let member_v = viewer(member, false, &[]);
    let admin_v = viewer(admin, true, &[]);
    let admin_dir_v = viewer(admin_director, true, &[]);

    let above = access(&db, &director_v, ceo).await.unwrap_err();
    let missing = access(&db, &director_v, Uuid::new_v4()).await.unwrap_err();
    assert_eq!(above.0, StatusCode::NOT_FOUND);
    assert_eq!(
        above.1, missing.1,
        "a higher post and a missing account share one 404"
    );
    assert!(access(&db, &director_v, member).await.is_ok());
    assert!(
        access(&db, &director_v, peer).await.is_ok(),
        "the same post can read, as reports allow"
    );
    assert!(
        access(&db, &viewer(peer, false, &[]), director)
            .await
            .is_ok(),
        "the other director can read back"
    );
    assert!(access(&db, &ceo_v, director).await.is_ok());
    assert!(access(&db, &member_v, director).await.is_err());
    assert!(
        access(&db, &admin_v, ceo).await.is_ok(),
        "a superadmin is not subject to the rank rule"
    );
    assert!(
        access(&db, &admin_dir_v, ceo).await.is_ok(),
        "a superadmin who is also a director can still read the CEO"
    );
    assert!(access(&db, &ceo_v, ceo).await.unwrap().is_none());

    sqlx::query("DELETE FROM org_units WHERE eve_id = $1")
        .bind(corp)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM eve_corporation_info WHERE corporation_id = $1")
        .bind(corp)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM accounts WHERE id = ANY($1)")
        .bind(vec![ceo, director, peer, member, admin, admin_director])
        .execute(&db)
        .await
        .unwrap();
}
