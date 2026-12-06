// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

use chrono::Duration;
use serde_json::Value;
use sqlx::{FromRow, PgPool};

/// Upper bound on retry backoff.
const MAX_BACKOFF_SECS: i64 = 900;

#[derive(Debug, FromRow)]
pub struct BackgroundJob {
    pub id: i64,
    pub queue: String,
    pub payload: Value,
    pub attempts: i16,
    pub max_attempts: i16,
}

/// Atomically claims the next due job ordered by priority (critical > standard > background).
/// `job_priority` is an enum, so `ASC` follows declaration order: critical first.
pub async fn claim_next_job(db: &PgPool) -> Result<Option<BackgroundJob>, sqlx::Error> {
    sqlx::query_as::<_, BackgroundJob>(
        "WITH next_job AS (
             SELECT id
             FROM background_jobs
             WHERE locked_at IS NULL AND failed_at IS NULL AND run_at <= NOW()
             ORDER BY priority ASC, run_at ASC
             FOR UPDATE SKIP LOCKED
             LIMIT 1
         )
         UPDATE background_jobs j
         SET locked_at = NOW(), attempts = attempts + 1
         FROM next_job
         WHERE j.id = next_job.id
         RETURNING j.id, j.queue, j.payload, j.attempts, j.max_attempts",
    )
    .fetch_optional(db)
    .await
}

pub async fn complete_job(db: &PgPool, job_id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM background_jobs WHERE id = $1")
        .bind(job_id)
        .execute(db)
        .await?;
    Ok(())
}

fn backoff_secs(attempts: i16) -> i64 {
    2_i64
        .saturating_pow(attempts.max(0) as u32)
        .min(MAX_BACKOFF_SECS)
}

/// Releases the lock with exponential backoff on failure, or dead-letters the job
/// (`failed_at` set, lock released) once it has used all its attempts.
pub async fn fail_job(db: &PgPool, job: &BackgroundJob, err_msg: &str) -> Result<(), sqlx::Error> {
    if job.attempts >= job.max_attempts {
        tracing::error!(job_id = job.id, queue = %job.queue, "Job exhausted retries: {err_msg}");
        sqlx::query(
            "UPDATE background_jobs
             SET locked_at = NULL, failed_at = NOW(), last_error = $1
             WHERE id = $2",
        )
        .bind(err_msg)
        .bind(job.id)
        .execute(db)
        .await?;
        return Ok(());
    }

    let next_run = chrono::Utc::now() + Duration::seconds(backoff_secs(job.attempts));

    sqlx::query(
        "UPDATE background_jobs
         SET locked_at = NULL, run_at = $1, last_error = $2
         WHERE id = $3",
    )
    .bind(next_run)
    .bind(err_msg)
    .bind(job.id)
    .execute(db)
    .await?;
    Ok(())
}

/// Recovers jobs whose worker died mid-run (crash, OOM, deploy) by expiring their lock.
/// Run this periodically (e.g. every minute) with a lease longer than any job's normal runtime.
/// Jobs that already used all attempts are dead-lettered instead of retried.
/// Returns the number of jobs recovered.
pub async fn release_stale_locks(
    db: &PgPool,
    lease: std::time::Duration,
) -> Result<u64, sqlx::Error> {
    let lease_secs = lease.as_secs_f64();
    let result = sqlx::query(
        "UPDATE background_jobs
         SET locked_at = NULL,
             failed_at = CASE WHEN attempts >= max_attempts THEN NOW() ELSE NULL END,
             last_error = 'Lock lease expired (worker crashed or timed out)'
         WHERE locked_at IS NOT NULL
           AND failed_at IS NULL
           AND locked_at < NOW() - make_interval(secs => $1)",
    )
    .bind(lease_secs)
    .execute(db)
    .await?;

    let n = result.rows_affected();
    if n > 0 {
        tracing::warn!(recovered = n, "Released stale background job locks");
    }
    Ok(n)
}

/// Queues a job for `queue` unless one is already waiting or running (dead-lettered jobs
/// don't count). Used by schedulers so a slow sweep is never queued twice.
/// Returns whether a job was added.
pub async fn enqueue_if_idle(
    db: &PgPool,
    queue: &str,
    priority: &str,
    max_attempts: i16,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "INSERT INTO background_jobs (queue, priority, payload, max_attempts)
         SELECT $1, $2::job_priority, '{}'::jsonb, $3
         WHERE NOT EXISTS (
             SELECT 1 FROM background_jobs WHERE queue = $1 AND failed_at IS NULL)",
    )
    .bind(queue)
    .bind(priority)
    .bind(max_attempts)
    .execute(db)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// Queues a job unless one is already waiting to start. Unlike [`enqueue_if_idle`], a job that is
/// currently running doesn't count: it may have read its inputs before the change that prompted
/// this call, so another run is needed. Returns whether a job was queued.
pub async fn enqueue_unless_waiting(
    db: &PgPool,
    queue: &str,
    priority: &str,
    max_attempts: i16,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "INSERT INTO background_jobs (queue, priority, payload, max_attempts)
         SELECT $1, $2::job_priority, '{}'::jsonb, $3
         WHERE NOT EXISTS (
             SELECT 1 FROM background_jobs
             WHERE queue = $1 AND failed_at IS NULL AND locked_at IS NULL)",
    )
    .bind(queue)
    .bind(priority)
    .bind(max_attempts)
    .execute(db)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// Deletes dead-lettered jobs older than `age`, so repeated failures can't grow the table
/// without bound. Returns the number removed.
pub async fn purge_dead_letters(db: &PgPool, age: std::time::Duration) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(
        "DELETE FROM background_jobs
         WHERE failed_at IS NOT NULL AND failed_at < NOW() - make_interval(secs => $1)",
    )
    .bind(age.as_secs_f64())
    .execute(db)
    .await?;
    Ok(result.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::backoff_secs;

    #[test]
    fn backoff_grows_then_caps_without_overflow() {
        assert_eq!(backoff_secs(0), 1);
        assert_eq!(backoff_secs(3), 8);
        assert_eq!(backoff_secs(10), 900);
        assert_eq!(backoff_secs(i16::MAX), 900);
        assert_eq!(backoff_secs(-1), 1);
    }
}
