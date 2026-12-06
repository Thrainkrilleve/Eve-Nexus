// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Integration tests against a real, migrated PostgreSQL database.
//!
//! Skipped unless `DATABASE_URL` is set. Migrations are applied automatically. They clear
//! `background_jobs`, so point them at a disposable database (e.g. a `nexus_test` DB in a throwaway container), never production.
//!
//! The live SDE import additionally needs `SDE_LIVE=1` (it downloads several tables from CCP).

use esi_engine::{names::NameResolver, sde::SdeUpdater, worker};
use sqlx::PgPool;
use std::time::Duration;

async fn db() -> Option<PgPool> {
    let url = std::env::var("DATABASE_URL").ok()?;
    let db = PgPool::connect(&url).await.expect("connect DATABASE_URL");
    // Apply migrations so a fresh database (e.g. a CI service container) works.
    // sqlx takes an advisory lock, so parallel tests migrating at once is safe.
    sqlx::migrate!("../../migrations")
        .run(&db)
        .await
        .expect("apply migrations");
    Some(db)
}

#[tokio::test]
async fn job_queue_lifecycle() {
    let Some(db) = db().await else {
        eprintln!("DATABASE_URL not set; skipping");
        return;
    };
    sqlx::query("DELETE FROM background_jobs")
        .execute(&db)
        .await
        .unwrap();

    let insert = |queue: &'static str, prio: &'static str, max: i16| {
        let db = db.clone();
        async move {
            sqlx::query_scalar::<_, i64>(
                "INSERT INTO background_jobs (queue, priority, payload, max_attempts)
                 VALUES ($1, $2::job_priority, '{}', $3) RETURNING id",
            )
            .bind(queue)
            .bind(prio)
            .bind(max)
            .fetch_one(&db)
            .await
            .unwrap()
        }
    };
    let bg = insert("test.background", "background", 5).await;
    let crit = insert("test.critical", "critical", 2).await;

    // Critical lane is claimed first.
    let job = worker::claim_next_job(&db).await.unwrap().expect("a job");
    assert_eq!(job.id, crit);
    assert_eq!(job.attempts, 1);

    // Failure schedules a retry in the future and releases the lock.
    worker::fail_job(&db, &job, "boom").await.unwrap();
    let (locked, failed, err): (
        Option<chrono::DateTime<chrono::Utc>>,
        Option<chrono::DateTime<chrono::Utc>>,
        Option<String>,
    ) = sqlx::query_as(
        "SELECT locked_at, failed_at, last_error FROM background_jobs WHERE id = $1",
    )
    .bind(crit)
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(locked.is_none() && failed.is_none());
    assert_eq!(err.as_deref(), Some("boom"));

    // Critical job is backing off, so the background job is next.
    let job2 = worker::claim_next_job(&db).await.unwrap().expect("a job");
    assert_eq!(job2.id, bg);

    // Simulate a crashed worker: lock older than the lease gets released.
    sqlx::query(
        "UPDATE background_jobs SET locked_at = NOW() - INTERVAL '10 minutes' WHERE id = $1",
    )
    .bind(bg)
    .execute(&db)
    .await
    .unwrap();
    assert_eq!(
        worker::release_stale_locks(&db, Duration::from_secs(300))
            .await
            .unwrap(),
        1
    );

    // Exhaust the critical job: second failure at max_attempts dead-letters it.
    sqlx::query("UPDATE background_jobs SET run_at = NOW() WHERE id = $1")
        .bind(crit)
        .execute(&db)
        .await
        .unwrap();
    let again = loop {
        let j = worker::claim_next_job(&db).await.unwrap().expect("a job");
        if j.id == crit {
            break j;
        }
        worker::complete_job(&db, j.id).await.unwrap(); // the recovered background job
    };
    assert_eq!(again.attempts, 2);
    worker::fail_job(&db, &again, "boom again").await.unwrap();
    let failed: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT failed_at FROM background_jobs WHERE id = $1")
            .bind(crit)
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(failed.is_some(), "exhausted job should be dead-lettered");

    // Drain whatever is still live (the recovered background job, if the loop above
    // reached the critical job first), then confirm the dead-lettered job is never claimed.
    sqlx::query("UPDATE background_jobs SET run_at = NOW() - INTERVAL '1 hour'")
        .execute(&db)
        .await
        .unwrap();
    while let Some(j) = worker::claim_next_job(&db).await.unwrap() {
        assert_ne!(j.id, crit, "dead-lettered job must not be claimed");
        worker::complete_job(&db, j.id).await.unwrap();
    }
    let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM background_jobs")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(remaining, 1, "only the dead-lettered job remains");

    // Scheduler: one open job per queue; a dead-lettered one doesn't block a new one.
    assert!(
        worker::enqueue_if_idle(&db, "test.sweep", "standard", 3)
            .await
            .unwrap()
    );
    assert!(
        !worker::enqueue_if_idle(&db, "test.sweep", "standard", 3)
            .await
            .unwrap()
    );
    sqlx::query("UPDATE background_jobs SET failed_at = NOW() WHERE queue = 'test.sweep'")
        .execute(&db)
        .await
        .unwrap();
    assert!(
        worker::enqueue_if_idle(&db, "test.sweep", "standard", 3)
            .await
            .unwrap()
    );

    // Purge: only dead letters older than the retention go.
    sqlx::query(
        "UPDATE background_jobs SET failed_at = NOW() - INTERVAL '8 days'
         WHERE id = $1",
    )
    .bind(crit)
    .execute(&db)
    .await
    .unwrap();
    let purged = worker::purge_dead_letters(&db, Duration::from_secs(7 * 24 * 3600))
        .await
        .unwrap();
    assert_eq!(
        purged, 1,
        "the 8-day-old dead letter goes; the fresh one stays"
    );
    let left: Vec<String> = sqlx::query_scalar("SELECT queue FROM background_jobs ORDER BY id")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(left, vec!["test.sweep", "test.sweep"]);
    sqlx::query("DELETE FROM background_jobs WHERE queue = 'test.sweep'")
        .execute(&db)
        .await
        .unwrap();

    // enqueue_unless_waiting: a waiting job blocks a second one; a running one doesn't.
    let q = "test.reevaluate";
    assert!(
        worker::enqueue_unless_waiting(&db, q, "standard", 3)
            .await
            .unwrap()
    );
    assert!(
        !worker::enqueue_unless_waiting(&db, q, "standard", 3)
            .await
            .unwrap()
    );
    sqlx::query("UPDATE background_jobs SET locked_at = NOW() WHERE queue = $1")
        .bind(q)
        .execute(&db)
        .await
        .unwrap();
    assert!(
        worker::enqueue_unless_waiting(&db, q, "standard", 3)
            .await
            .unwrap(),
        "a change made while the job runs needs another run"
    );
    let open: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM background_jobs WHERE queue = $1")
        .bind(q)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(open, 2);
    sqlx::query("DELETE FROM background_jobs WHERE queue = $1")
        .bind(q)
        .execute(&db)
        .await
        .unwrap();
}

#[tokio::test]
async fn live_sde_import() {
    if std::env::var("SDE_LIVE").as_deref() != Ok("1") {
        eprintln!("SDE_LIVE not set; skipping");
        return;
    }
    let Some(db) = db().await else {
        eprintln!("DATABASE_URL not set; skipping");
        return;
    };
    let http = reqwest::Client::builder()
        .user_agent("EVE-Nexus-tests/0.1")
        .timeout(Duration::from_secs(300))
        .build()
        .unwrap();
    let updater = SdeUpdater::new(http, db.clone());

    sqlx::query("DELETE FROM sde_meta")
        .execute(&db)
        .await
        .unwrap();
    assert!(
        updater.sync_if_outdated().await.expect("import"),
        "first run imports"
    );
    assert!(
        !updater.sync_if_outdated().await.expect("recheck"),
        "second run is a no-op"
    );

    let rifter: (String, i32) =
        sqlx::query_as("SELECT name, group_id FROM sde_types WHERE type_id = 587")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(rifter, ("Rifter".to_string(), 25));

    let (types, groups, systems): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM sde_types), (SELECT COUNT(*) FROM sde_groups), (SELECT COUNT(*) FROM sde_solar_systems)",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    eprintln!("imported types={types} groups={groups} systems={systems}");
    assert!(types > 10_000 && groups > 500 && systems > 5_000);
}

/// Offline: every ID is answerable from the SDE tables or the name cache, so no ESI call is made.
#[tokio::test]
async fn name_resolution_from_sde_and_cache() {
    let Some(db) = db().await else {
        eprintln!("DATABASE_URL not set; skipping");
        return;
    };
    // Same values the real SDE carries, so this is harmless on an imported database.
    for sql in [
        "INSERT INTO sde_factions VALUES (500001, 'Caldari State') ON CONFLICT DO NOTHING",
        "INSERT INTO sde_regions VALUES (10000002, 'The Forge') ON CONFLICT DO NOTHING",
        "INSERT INTO sde_constellations VALUES (20000020, 10000002, 'Kimotoro') ON CONFLICT DO NOTHING",
        "INSERT INTO sde_solar_systems VALUES (30000142, 20000020, 10000002, 'Jita', 0.9459) ON CONFLICT DO NOTHING",
        "INSERT INTO sde_categories VALUES (6, 'Ship', true) ON CONFLICT DO NOTHING",
        "INSERT INTO sde_groups VALUES (25, 6, 'Frigate', true) ON CONFLICT DO NOTHING",
        "INSERT INTO sde_types (type_id, group_id, name, published) VALUES (587, 25, 'Rifter', true) ON CONFLICT DO NOTHING",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    sqlx::query(
        "INSERT INTO eve_entity_names (id, category, name, resolved_at) VALUES
             (2112999001, 'character', 'Cached Pilot', NOW()),
             (2112999002, 'unresolvable', NULL, NOW()),
             (63000001, 'station', 'Example Station', NOW())
         ON CONFLICT (id) DO UPDATE SET category = EXCLUDED.category, name = EXCLUDED.name, resolved_at = NOW()",
    )
    .execute(&db)
    .await
    .unwrap();

    let resolver = NameResolver::new(
        reqwest::Client::new(),
        db.clone(),
        esi_engine::rate_limit::RateLimitTracker::default(),
    );
    let names = resolver
        .resolve(&[
            500001, 10000002, 20000020, 30000142, 2112999001, 2112999002, 40009087, 587, 587,
            63_000_001,
        ])
        .await
        .unwrap();
    let get = |id: i64| {
        names
            .get(&id)
            .map(|n| (n.name.as_str(), n.category.as_str()))
    };
    assert_eq!(get(500001), Some(("Caldari State", "faction")));
    assert_eq!(get(10000002), Some(("The Forge", "region")));
    assert_eq!(get(20000020), Some(("Kimotoro", "constellation")));
    assert_eq!(get(30000142), Some(("Jita", "solar_system")));
    assert_eq!(get(2112999001), Some(("Cached Pilot", "character")));
    assert_eq!(get(2112999002), None, "cached unresolvable IDs are omitted");
    assert_eq!(get(63_000_001), Some(("Example Station", "station")));
    assert_eq!(get(40009087), None, "celestials are never sent to ESI");
    assert_eq!(get(587), None, "type IDs are not universe IDs");
    assert_eq!(names.len(), 6);

    let types = resolver
        .resolve_types(&[587, 587, 999_999_999])
        .await
        .unwrap();
    let rifter = &types[&587];
    assert_eq!(
        (
            rifter.name.as_str(),
            rifter.group_name.as_deref(),
            rifter.category_name.as_deref()
        ),
        ("Rifter", Some("Frigate"), Some("Ship"))
    );
    assert_eq!(types.len(), 1);

    sqlx::query("DELETE FROM eve_entity_names WHERE id IN (2112999001, 2112999002, 63000001)")
        .execute(&db)
        .await
        .unwrap();
}
