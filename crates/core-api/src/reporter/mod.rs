// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Background checks: a port of Reporter (aa-reporter 0.17.1) into Sovrel. The detection rules
//! themselves are not in the public repository; see `checks.rs`.
//!
//! - **Checks** (`checks.rs`) read Sovrel's own detail tables (wallet journal, contracts,
//!   contacts, mail headers, killmails, corp history) and store **findings** with evidence.
//!   Each run only reads rows newer than a per-character checkpoint, plus look-back windows.
//! - **Lists** (`lists.rs`): hostile and friendly entities, from home corps' and alliances'
//!   standings, blacklists (`blacklist.rs`) and manual entries.
//! - **Report** (`report.rs`, `describe.rs`): findings → patterns (data, `reporter_patterns`) →
//!   score → plain-English sentences. Built when viewed; nothing about who is on Sovrel is stored.
//! - **Alerts** (`alerts.rs`): new High and Medium items and new registrations to a Discord
//!   webhook, once each, plus a digest.
//!
//! Rules carried over from Reporter: no LLM; every finding keeps the IDs of the rows behind it;
//! player-written text (mail subjects, contract titles, donation reasons) is data, never quoted
//! at length and never a mail subject; the detection logic stays out of public places.

// Row tuples straight from SQL read more plainly than one-off structs.
#![allow(clippy::type_complexity)]

pub mod alerts;
pub mod api;
pub mod blacklist;
pub mod checks;
pub mod describe;
// Helpers for the detection checks, which are not in the public repository.
#[allow(dead_code)]
pub mod lists;
#[allow(dead_code)]
pub mod lookups;
pub mod purge;
pub mod report;
pub mod runner;

#[cfg(test)]
mod authz_tests;

use crate::{AppState, vault::EncryptedToken};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::BTreeMap;

/// Background queue for a full check run (lists, checks, reports, alerts).
pub const RUN_QUEUE: &str = "reporter.run";
/// Background queue for counterparty lookups (public ESI), in small batches.
pub const LOOKUP_QUEUE: &str = "reporter.lookups";
/// Background queue for the alliance blacklist sheet, fetched daily.
pub const SHEET_QUEUE: &str = "reporter.blacklist_sheet";
/// Background queue for the digest (daily or weekly; the job decides whether it is due).
pub const DIGEST_QUEUE: &str = "reporter.digest";

/// Permission: lists, report rules, thresholds, alerts and the blacklist sheet.
pub const MANAGE_PERMISSION: &str = "reporter.manage";
/// Permission: blacklist and un-blacklist accounts and entities.
pub const BLACKLIST_PERMISSION: &str = "blacklist.manage";
/// Permissions: read blacklist reasons marked restricted / ultra restricted.
pub const RESTRICTED_PERMISSION: &str = "blacklist.view_restricted";
pub const ULTRA_PERMISSION: &str = "blacklist.view_ultra_restricted";

const CONFIG_KEY: &str = "reporter.config";
const WEBHOOK_KEY: &str = "reporter.discord_webhook";
const WEBHOOK_AAD: &[u8] = b"sovrel:reporter:discord-webhook";

/// Finding severities, as stored.
pub const LOW: i16 = 10;
pub const MEDIUM: i16 = 20;
pub const HIGH: i16 = 30;

/// Defaults for every threshold. A key missing from the stored config falls back to these.
pub const DEFAULT_THRESHOLDS: &[(&str, f64, &str)] = &[
    (
        "isk_medium_amount",
        1_000_000_000.0,
        "A donation this large (ISK) is Medium",
    ),
    (
        "hostile_standing_max",
        -5.0,
        "Standing at or below this is hostile",
    ),
    (
        "friendly_standing_min",
        5.0,
        "Standing at or above this is friendly",
    ),
    (
        "hostile_mail_days",
        90.0,
        "Members: mail this recent is checked against the hostile list",
    ),
    (
        "member_report_days",
        90.0,
        "Members: activity this recent reaches the report",
    ),
    (
        "applicant_background_days",
        365.0,
        "Applicants: older items are background",
    ),
    ("corp_hop_days", 30.0, "A stay this short is a hop"),
    ("lookup_batch", 100.0, "Counterparties looked up per run"),
    (
        "lookup_refresh_days",
        7.0,
        "Look a counterparty up again after this long",
    ),
    (
        "corp_cluster_min_characters",
        3.0,
        "Off-Sovrel counterparties in one corp",
    ),
];

/// Reporter's settings (one row in `system_config`). The webhook URL is stored apart, sealed.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub thresholds: BTreeMap<String, f64>,
    /// Findings not seen for this long are deleted (real player data).
    pub retention_days: i64,
    pub alert_mediums: bool,
    pub alert_new_users: bool,
    /// off | daily | weekly
    pub digest: String,
    pub alliance_blacklist_url: String,
    pub alliance_blacklist_status: String,
    pub alliance_blacklist_fetched_at: Option<DateTime<Utc>>,
    /// Last attempt, successful or not (a failing sheet is retried hourly, not every tick).
    pub alliance_blacklist_tried_at: Option<DateTime<Utc>>,
    /// When alerts were first switched on: items that existed then are recorded, not posted.
    pub alerts_baseline_at: Option<DateTime<Utc>>,
    pub medium_alerts_baseline_at: Option<DateTime<Utc>>,
    pub new_users_baseline_at: Option<DateTime<Utc>>,
    pub digest_sent_at: Option<DateTime<Utc>>,
    /// Hash of the hostile list at the last run; a change re-checks stored findings.
    pub hostile_fingerprint: String,
    pub last_run_at: Option<DateTime<Utc>>,
    pub last_run: serde_json::Value,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            thresholds: BTreeMap::new(),
            retention_days: 180,
            alert_mediums: true,
            alert_new_users: true,
            digest: "daily".into(),
            alliance_blacklist_url: String::new(),
            alliance_blacklist_status: String::new(),
            alliance_blacklist_fetched_at: None,
            alliance_blacklist_tried_at: None,
            alerts_baseline_at: None,
            medium_alerts_baseline_at: None,
            new_users_baseline_at: None,
            digest_sent_at: None,
            hostile_fingerprint: String::new(),
            last_run_at: None,
            last_run: serde_json::Value::Null,
        }
    }
}

/// Findings are kept at least a week and at most a year. A stored value outside that
/// range (an older install could save 3650) is clamped when it is used.
pub const RETENTION_MIN: i64 = 7;
pub const RETENTION_MAX: i64 = 365;

impl Config {
    pub fn retention(&self) -> i64 {
        self.retention_days.clamp(RETENTION_MIN, RETENTION_MAX)
    }

    pub fn threshold(&self, key: &str) -> f64 {
        if let Some(v) = self.thresholds.get(key) {
            return *v;
        }
        DEFAULT_THRESHOLDS
            .iter()
            .find(|(k, _, _)| *k == key)
            .map(|(_, v, _)| *v)
            .unwrap_or_else(|| panic!("unknown Reporter threshold {key}"))
    }
    pub fn days(&self, key: &str) -> chrono::Duration {
        chrono::Duration::seconds((self.threshold(key) * 86_400.0) as i64)
    }
    #[allow(dead_code)] // used by the private checks
    pub fn minutes(&self, key: &str) -> chrono::Duration {
        chrono::Duration::seconds((self.threshold(key) * 60.0) as i64)
    }
}

/// Whether the alliance sheet should be fetched now: daily, and hourly after a failure.
pub fn sheet_due(config: &Config, now: DateTime<Utc>) -> bool {
    if config.alliance_blacklist_url.trim().is_empty() {
        return false;
    }
    let fresh = config
        .alliance_blacklist_fetched_at
        .is_some_and(|t| now - t < chrono::Duration::hours(23));
    let tried = config
        .alliance_blacklist_tried_at
        .is_some_and(|t| now - t < chrono::Duration::hours(1));
    !fresh && !tried
}

pub async fn load_config(db: &PgPool) -> Result<Config, sqlx::Error> {
    let stored: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM system_config WHERE key = $1")
            .bind(CONFIG_KEY)
            .fetch_optional(db)
            .await?;
    Ok(stored
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default())
}

pub async fn save_config<'e>(
    db: impl sqlx::PgExecutor<'e>,
    config: &Config,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO system_config (key, value, is_secret) VALUES ($1, $2, FALSE)
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = NOW()",
    )
    .bind(CONFIG_KEY)
    .bind(serde_json::to_value(config).unwrap_or_default())
    .execute(db)
    .await?;
    Ok(())
}

/// The Discord webhook for alerts, unsealed. `Ok(None)` when it is not set. `Err` when a
/// stored secret cannot be decrypted, so the settings page can say so instead of looking unset.
pub async fn webhook(state: &AppState) -> Result<Option<String>, String> {
    let row: Option<(Option<Vec<u8>>, Option<Vec<u8>>, Option<i16>)> = sqlx::query_as(
        "SELECT secret_ciphertext, secret_nonce, secret_key_version FROM system_config WHERE key = $1",
    )
    .bind(WEBHOOK_KEY)
    .fetch_optional(&state.db)
    .await
    .map_err(|e| e.to_string())?;
    let Some((Some(ct), Some(nonce), Some(version))) = row else {
        return Ok(None);
    };
    match state.vault.decrypt(version, &ct, &nonce, WEBHOOK_AAD) {
        Ok(s) => Ok(Some(s.to_string())),
        Err(e) => Err(format!("could not decrypt the webhook ({e})")),
    }
}

/// Last six characters of the webhook's numeric id, for the audit log. Never the token.
pub fn webhook_id_suffix(url: &str) -> Option<String> {
    let path = reqwest::Url::parse(url).ok()?.path().to_string();
    let mut parts = path.split('/').filter(|s| !s.is_empty());
    let _api = parts.next()?;
    let _webhooks = parts.next()?;
    let id = parts.next()?;
    let suffix: String = id
        .chars()
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    (!suffix.is_empty()).then_some(suffix)
}

/// Seals and stores the webhook, or removes it (`None`).
pub async fn set_webhook(
    state: &AppState,
    tx: &mut crate::admin::Tx<'_>,
    url: Option<&str>,
) -> Result<(), String> {
    match url {
        None => {
            sqlx::query("DELETE FROM system_config WHERE key = $1")
                .bind(WEBHOOK_KEY)
                .execute(&mut **tx)
                .await
                .map_err(|e| e.to_string())?;
        }
        Some(url) => {
            let EncryptedToken {
                key_version,
                ciphertext,
                nonce,
            } = state
                .vault
                .encrypt(url, WEBHOOK_AAD)
                .map_err(|e| e.to_string())?;
            sqlx::query(
                "INSERT INTO system_config (key, value, is_secret, secret_ciphertext, secret_nonce,
                                            secret_key_version)
                 VALUES ($1, 'null'::jsonb, TRUE, $2, $3, $4)
                 ON CONFLICT (key) DO UPDATE SET secret_ciphertext = EXCLUDED.secret_ciphertext,
                     secret_nonce = EXCLUDED.secret_nonce,
                     secret_key_version = EXCLUDED.secret_key_version, updated_at = NOW()",
            )
            .bind(WEBHOOK_KEY)
            .bind(ciphertext)
            .bind(nonce)
            .bind(key_version)
            .execute(&mut **tx)
            .await
            .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// EVE ID ranges (CCP's documented allocation).
pub fn is_npc(id: i64) -> bool {
    (500_000..1_000_000).contains(&id)
        || (1_000_000..2_000_000).contains(&id)
        || (3_000_000..4_000_000).contains(&id)
}

/// Whether a party might be a player character. `category` is the resolved name's category
/// when Sovrel knows it; else the ID range decides.
pub fn is_player_character(id: i64, category: Option<&str>) -> bool {
    if id <= 0 || is_npc(id) {
        return false;
    }
    category.is_none_or(|c| c == "character")
}

/// Whether an account is an applicant: no State, or the default (guest) State. Applicants are
/// vetted on everything; members on recent activity only.
pub async fn is_applicant(db: &PgPool, account: uuid::Uuid) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT a.state_id IS NULL OR COALESCE(s.is_default, TRUE)
         FROM accounts a LEFT JOIN states s ON s.id = a.state_id WHERE a.id = $1",
    )
    .bind(account)
    .fetch_optional(db)
    .await
    .map(|v| v.unwrap_or(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retention_is_capped_at_a_year() {
        let mut c = Config::default();
        assert_eq!(c.retention(), 180);
        c.retention_days = 3650;
        assert_eq!(c.retention(), RETENTION_MAX);
        c.retention_days = 1;
        assert_eq!(c.retention(), RETENTION_MIN);
    }

    #[test]
    fn rank_comparison() {
        use crate::account::{LeadershipPost, blacklist_protected, strictly_outranks};
        let ceo = LeadershipPost { depth: 2, role: 0 };
        let director = LeadershipPost { depth: 2, role: 1 };
        let alliance = LeadershipPost { depth: 1, role: 0 };
        assert!(strictly_outranks(Some(director), Some(ceo)));
        assert!(!strictly_outranks(Some(ceo), Some(director)));
        assert!(strictly_outranks(Some(director), Some(alliance)));
        assert!(!strictly_outranks(None, None));
        assert!(blacklist_protected(Some(director), Some(ceo)));
        assert!(blacklist_protected(Some(director), Some(director)));
        assert!(!blacklist_protected(Some(ceo), Some(director)));
        assert!(!blacklist_protected(None, None));
        assert!(blacklist_protected(None, Some(ceo)));
        assert_eq!(super::api::clamp_window(Some(10_000.0)), Some(365.0));
        assert_eq!(super::api::clamp_window(Some(0.2)), Some(1.0));
        assert_eq!(super::api::clamp_window(Some(f64::NAN)), None);
    }

    #[test]
    fn thresholds_fall_back_to_defaults() {
        let mut c = Config::default();
        assert_eq!(c.threshold("corp_hop_days"), 30.0);
        c.thresholds.insert("corp_hop_days".into(), 10.0);
        assert_eq!(c.threshold("corp_hop_days"), 10.0);
        assert_eq!(c.days("corp_hop_days"), chrono::Duration::days(10));
    }

    #[test]
    fn party_kinds() {
        assert!(!is_player_character(1_000_125, None)); // NPC corp
        assert!(!is_player_character(3_008_416, None)); // agent
        assert!(!is_player_character(500_001, None)); // faction
        assert!(is_player_character(2_120_829_300, None));
        assert!(!is_player_character(98_000_001, Some("corporation")));
    }
}
