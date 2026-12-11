// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! The upgrade path: a database migrated by the last release must accept this tree's migrations.
//!
//! CI writes the last release's `migrations/` to a folder with
//! `scripts/check_released_migrations.py TAG --extract DIR` and sets `SOVREL_PREV_MIGRATIONS`.
//! Without it, or without `DATABASE_URL`, the test is skipped.

use std::path::Path;

use sqlx::AssertSqlSafe;
use sqlx::migrate::Migrator;
use sqlx::postgres::{PgConnectOptions, PgPool};

#[tokio::test]
async fn last_release_upgrades_to_this_tree() {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("DATABASE_URL not set; skipping");
        return;
    };
    let Ok(prev) = std::env::var("SOVREL_PREV_MIGRATIONS") else {
        eprintln!("SOVREL_PREV_MIGRATIONS not set; skipping");
        return;
    };

    // A database of its own, so the other tests' shared schema can't hide a problem.
    // The name is built from the process id, not from input, so it is safe to splice in.
    let name = format!("sovrel_upgrade_{}", std::process::id());
    let admin = PgPool::connect(&url).await.expect("connect DATABASE_URL");
    sqlx::query(AssertSqlSafe(format!(
        "DROP DATABASE IF EXISTS {name} WITH (FORCE)"
    )))
    .execute(&admin)
    .await
    .unwrap();
    sqlx::query(AssertSqlSafe(format!("CREATE DATABASE {name}")))
        .execute(&admin)
        .await
        .expect("create the upgrade database (needs CREATEDB)");

    let opts: PgConnectOptions = url.parse().expect("parse DATABASE_URL");
    let db = PgPool::connect_with(opts.database(&name)).await.unwrap();

    let released = Migrator::new(Path::new(&prev))
        .await
        .expect("read the last release's migrations");
    released
        .run(&db)
        .await
        .expect("the last release's migrations apply to an empty database");

    let result = sqlx::migrate!("../../migrations").run(&db).await;

    db.close().await;
    sqlx::query(AssertSqlSafe(format!(
        "DROP DATABASE IF EXISTS {name} WITH (FORCE)"
    )))
    .execute(&admin)
    .await
    .unwrap();

    result.expect(
        "this tree's migrations apply on top of the last release \
         (a checksum error means a released migration was edited)",
    );
}
