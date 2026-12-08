// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! The database backups' last result, for System Health. The `backup` Compose service
//! (`docker/backup/backup.sh`) writes it to `system_config` ('backup.status') after each run;
//! Sovrel only reads it.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

const KEY: &str = "backup.status";
/// A good backup older than this is late: the service runs daily.
const STALE_AFTER_HOURS: i64 = 36;

/// What the backup script stores.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Stored {
    ok: bool,
    at: Option<DateTime<Utc>>,
    reason: String,
    keep_days: Option<i64>,
    hour_utc: Option<i64>,
    last_ok_at: Option<DateTime<Utc>>,
    last_ok_file: Option<String>,
    last_ok_bytes: Option<i64>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct BackupStatus {
    /// `none` (no backup service has reported), `ok`, `stale` (no good backup for 36 hours)
    /// or `failed` (the last run failed).
    pub state: &'static str,
    /// The last run, good or not.
    pub last_run_at: Option<DateTime<Utc>>,
    /// Why the last run failed.
    pub reason: Option<String>,
    pub last_ok_at: Option<DateTime<Utc>>,
    pub last_ok_file: Option<String>,
    pub last_ok_bytes: Option<i64>,
    pub keep_days: Option<i64>,
    pub hour_utc: Option<i64>,
}

pub async fn load(db: &PgPool) -> BackupStatus {
    let value: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM system_config WHERE key = $1")
            .bind(KEY)
            .fetch_optional(db)
            .await
            .ok()
            .flatten();
    from_value(value, Utc::now())
}

fn from_value(value: Option<serde_json::Value>, now: DateTime<Utc>) -> BackupStatus {
    let Some(stored) = value.and_then(|v| serde_json::from_value::<Stored>(v).ok()) else {
        return BackupStatus {
            state: "none",
            last_run_at: None,
            reason: None,
            last_ok_at: None,
            last_ok_file: None,
            last_ok_bytes: None,
            keep_days: None,
            hour_utc: None,
        };
    };
    let fresh = stored
        .last_ok_at
        .is_some_and(|t| now - t <= Duration::hours(STALE_AFTER_HOURS));
    let state = if !stored.ok {
        "failed"
    } else if fresh {
        "ok"
    } else {
        "stale"
    };
    BackupStatus {
        state,
        last_run_at: stored.at,
        reason: (!stored.ok && !stored.reason.is_empty()).then_some(stored.reason),
        last_ok_at: stored.last_ok_at,
        last_ok_file: stored.last_ok_file,
        last_ok_bytes: stored.last_ok_bytes,
        keep_days: stored.keep_days,
        hour_utc: stored.hour_utc,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    #[test]
    fn none_when_nothing_reported() {
        assert_eq!(from_value(None, Utc::now()).state, "none");
    }

    #[test]
    fn ok_then_stale_after_36_hours() {
        let v = json!({
            "ok": true, "at": "2026-12-08T03:00:05Z", "file": "sovrel-x.dump", "bytes": 10,
            "reason": "", "keep_days": 14, "hour_utc": 3,
            "last_ok_at": "2026-12-08T03:00:05Z", "last_ok_file": "sovrel-x.dump",
            "last_ok_bytes": 10
        });
        let s = from_value(Some(v.clone()), at("2026-12-09T12:00:00Z"));
        assert_eq!(s.state, "ok");
        assert_eq!(s.last_ok_bytes, Some(10));
        assert_eq!(s.reason, None);
        assert_eq!(
            from_value(Some(v), at("2026-12-09T16:00:00Z")).state,
            "stale"
        );
    }

    #[test]
    fn failed_keeps_the_last_good_backup() {
        let v = json!({
            "ok": false, "at": "2026-12-09T03:00:05Z", "file": "", "bytes": 0,
            "reason": "pg_dump failed", "keep_days": 14, "hour_utc": 3,
            "last_ok_at": "2026-12-08T03:00:05Z", "last_ok_file": "sovrel-x.dump",
            "last_ok_bytes": 10
        });
        let s = from_value(Some(v), at("2026-12-09T04:00:00Z"));
        assert_eq!(s.state, "failed");
        assert_eq!(s.reason.as_deref(), Some("pg_dump failed"));
        assert_eq!(s.last_ok_file.as_deref(), Some("sovrel-x.dump"));
    }

    #[test]
    fn failed_with_no_good_backup_ever() {
        let v = json!({ "ok": false, "at": "2026-12-09T03:00:05Z", "reason": "pg_dump failed",
                        "last_ok_at": null });
        let s = from_value(Some(v), at("2026-12-09T04:00:00Z"));
        assert_eq!(s.state, "failed");
        assert_eq!(s.last_ok_at, None);
    }
}
