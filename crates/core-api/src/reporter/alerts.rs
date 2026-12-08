// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! New High (and Medium) report items and new registrations to a Discord webhook, once each,
//! plus a daily or weekly digest (Reporter's `alerts.py`).
//!
//! - An item is the same while its account, pattern and names are: new evidence for it doesn't
//!   post again, a new counterparty or group does.
//! - The first time alerts can post, everything that already exists is recorded, not posted
//!   (the baseline), so switching alerts on doesn't flood the channel. Medium alerts and
//!   registration notices get their own baselines.
//! - A message is the item's sentence and a link to the report. Blacklist reasons, mail and other
//!   evidence stay on Sovrel. Mentions are off and Discord formatting in names is escaped.
//! - At most MAX_POSTS per run; the rest are summed up in one more message.

use super::{Config, report::Report, save_config, webhook};
use crate::AppState;
use chrono::{DateTime, Duration, Utc};
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, sync::LazyLock};
use uuid::Uuid;

/// Webhook posts do not follow redirects. A stored URL that 302s somewhere else would
/// otherwise send the message (and the URL, which carries the webhook token) there.
fn webhook_http() -> &'static reqwest::Client {
    static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .expect("webhook client")
    });
    &CLIENT
}

const MAX_POSTS: usize = 10;
/// Discord allows about 5 webhook posts per 2 seconds.
const PAUSE: std::time::Duration = std::time::Duration::from_millis(500);
const WEBHOOK_HOSTS: [&str; 4] = [
    "discord.com",
    "discordapp.com",
    "canary.discord.com",
    "ptb.discord.com",
];
const RED: u32 = 0xDC3545;
const AMBER: u32 = 0xFFC107;
const BLUE: u32 = 0x0DCAF0;
const DIGEST_LINES: usize = 10;
const DIGEST_KEEP_DAYS: i64 = 90;

static MARKDOWN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([\\*_~`|>\[\]])").unwrap());

pub fn escape_markdown(text: &str) -> String {
    MARKDOWN.replace_all(text, r"\$1").into_owned()
}

/// Markdown escape plus broken URLs, so a character name cannot become a clickable link.
pub fn escape_alert(text: &str) -> String {
    escape_markdown(text)
        .replace("://", ":\u{200b}//")
        .replace("www.", "www.\u{200b}")
}

/// What Discord is told. The finding sentence stays in Sovrel: it can quote a donation
/// reason or draw a conclusion ("likely an alt"), and neither belongs in a webhook.
fn alert_line(severity: &str, applicant: bool) -> String {
    let who = if applicant {
        "An applicant"
    } else {
        "A member"
    };
    format!(
        "{who} has a new {severity} report item. Open the report in Sovrel to review it. This message does not say what was found."
    )
}

pub fn valid_webhook(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https"
            && u.host_str().is_some_and(|h| WEBHOOK_HOSTS.contains(&h))
            && u.path().starts_with("/api/webhooks/")
    })
}

pub fn item_key(account: Uuid, pattern: &str, names: &[String]) -> String {
    let mut names: Vec<String> = names
        .iter()
        .filter(|n| !n.is_empty())
        .map(|n| n.to_lowercase())
        .collect();
    names.sort();
    hex::encode(Sha256::digest(
        format!("{account}|{pattern}|{}", names.join("|")).as_bytes(),
    ))
}

fn new_user_key(account: Uuid) -> String {
    hex::encode(Sha256::digest(format!("{account}|new-user").as_bytes()))
}

fn report_url(state: &AppState, account: Uuid) -> String {
    format!(
        "{}/account/{account}?tab=report",
        state.config.public_url.trim_end_matches('/')
    )
}

async fn post(_state: &AppState, url: &str, payload: Value) -> Result<(), String> {
    post_as(url, payload, "Sovrel checks").await
}

/// Posts to a Discord webhook as `username`. Mentions are off unless the payload carries its own
/// `allowed_mentions` (timer pings a leader chose). Retries once on 429.
pub(crate) async fn post_as(url: &str, payload: Value, username: &str) -> Result<(), String> {
    let mut payload = payload;
    if payload.get("allowed_mentions").is_none() {
        payload["allowed_mentions"] = json!({ "parse": [] });
    }
    payload["username"] = json!(username);
    for attempt in 0..2 {
        let res = webhook_http()
            .post(url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| e.without_url().to_string())?;
        if res.status().as_u16() == 429 && attempt == 0 {
            let wait = res
                .json::<Value>()
                .await
                .ok()
                .and_then(|v| v["retry_after"].as_f64())
                .unwrap_or(1.0)
                .min(10.0);
            tokio::time::sleep(std::time::Duration::from_secs_f64(wait)).await;
            continue;
        }
        if !res.status().is_success() {
            return Err(format!("Discord returned {}", res.status()));
        }
        return Ok(());
    }
    Err("Discord rate limit".into())
}

/// One incident message to the configured Discord webhook. No webhook, or a rejected post,
/// is an error string and does not include the webhook URL. Mentions stay off.
pub async fn notify_incident(state: &AppState, content: &str) -> Result<(), String> {
    let url = usable_webhook(state).await?;
    post(
        state,
        &url,
        json!({
            "content": content.chars().take(1800).collect::<String>(),
            "allowed_mentions": { "parse": [] },
        }),
    )
    .await
}

/// The webhook when alerts can post; otherwise why not.
async fn usable_webhook(state: &AppState) -> Result<String, String> {
    match webhook(state).await {
        Ok(None) => Err("no webhook".into()),
        Ok(Some(url)) if !valid_webhook(&url) => Err("invalid webhook".into()),
        Ok(Some(url)) => Ok(url),
        Err(e) => Err(e),
    }
}

/// Account → its main character's name (or the first character's).
async fn who(state: &AppState, account: Uuid) -> String {
    sqlx::query_scalar(
        "SELECT character_name FROM characters WHERE account_id = $1
         ORDER BY is_main DESC, character_name LIMIT 1",
    )
    .bind(account)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten()
    .unwrap_or_else(|| "Unknown account".into())
}

struct Candidate<'a> {
    account: Uuid,
    applicant: bool,
    severity: &'static str,
    pattern: &'a str,
    key: String,
}

async fn record(state: &AppState, c: &Candidate<'_>, posted: bool) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO reporter_alerts_sent (key, account_id, pattern_key, text, posted)
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT (key) DO NOTHING",
    )
    .bind(&c.key)
    .bind(c.account)
    .bind(c.pattern)
    .bind(alert_line(c.severity, c.applicant))
    .bind(posted)
    .execute(&state.db)
    .await?;
    Ok(())
}

/// Posts this run's new items. Returns counts for the run log.
pub async fn send_new(
    state: &AppState,
    config: &mut Config,
    reports: &[(Uuid, Report)],
) -> Result<Value, String> {
    let url = match usable_webhook(state).await {
        Ok(u) => u,
        Err(why) => return Ok(json!({ "skipped": why })),
    };
    let levels: &[&str] = if config.alert_mediums {
        &["high", "medium"]
    } else {
        &["high"]
    };
    let mut candidates: Vec<Candidate> = reports
        .iter()
        .flat_map(|(account, report)| {
            report
                .items
                .iter()
                .filter(|i| levels.contains(&i.severity))
                .map(|i| Candidate {
                    account: *account,
                    applicant: report.applicant,
                    severity: i.severity,
                    pattern: &i.pattern,
                    key: item_key(*account, &i.pattern, &i.names),
                })
        })
        .collect();
    // High first if the run is capped.
    candidates.sort_by_key(|c| c.severity != "high");
    let keys: Vec<String> = candidates.iter().map(|c| c.key.clone()).collect();
    let sent: HashSet<String> =
        sqlx::query_scalar("SELECT key FROM reporter_alerts_sent WHERE key = ANY($1)")
            .bind(&keys)
            .fetch_all(&state.db)
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .collect();
    let mut new: Vec<Candidate> = candidates
        .into_iter()
        .filter(|c| !sent.contains(&c.key))
        .collect();

    let now = Utc::now();
    if config.alerts_baseline_at.is_none() {
        for c in &new {
            record(state, c, false).await.map_err(|e| e.to_string())?;
        }
        config.alerts_baseline_at = Some(now);
        if config.alert_mediums {
            config.medium_alerts_baseline_at = Some(now);
        }
        save_config(&state.db, config)
            .await
            .map_err(|e| e.to_string())?;
        return Ok(json!({ "baseline": new.len() }));
    }
    let mut medium_baseline = 0;
    if config.alert_mediums && config.medium_alerts_baseline_at.is_none() {
        for c in new.iter().filter(|c| c.severity == "medium") {
            record(state, c, false).await.map_err(|e| e.to_string())?;
            medium_baseline += 1;
        }
        new.retain(|c| c.severity != "medium");
        config.medium_alerts_baseline_at = Some(now);
        save_config(&state.db, config)
            .await
            .map_err(|e| e.to_string())?;
    }

    let (mut posted, mut failed) = (0, 0);
    for (n, c) in new.iter().take(MAX_POSTS).enumerate() {
        if n > 0 {
            tokio::time::sleep(PAUSE).await;
        }
        let name = escape_alert(&who(state, c.account).await);
        let embed = json!({
            "title": format!("{}: {name}", capitalize(c.severity))
                .chars().take(256).collect::<String>(),
            "url": report_url(state, c.account),
            "description": alert_line(c.severity, c.applicant),
            "color": if c.severity == "high" { RED } else { AMBER },
            "footer": { "text": if c.applicant { "Applicant" } else { "Member" } },
        });
        match post(state, &url, json!({ "embeds": [embed] })).await {
            Ok(()) => {
                record(state, c, true).await.map_err(|e| e.to_string())?;
                posted += 1;
            }
            Err(e) => {
                tracing::warn!(error = %e, "Reporter: Discord alert failed");
                failed += 1;
            }
        }
    }
    let rest = &new[new.len().min(MAX_POSTS)..];
    if !rest.is_empty() && failed == 0 {
        let accounts: HashSet<Uuid> = rest.iter().map(|c| c.account).collect();
        tokio::time::sleep(PAUSE).await;
        let text = format!(
            "…and {} more new report item{} for {} account{}. See Members in Sovrel.",
            rest.len(),
            if rest.len() == 1 { "" } else { "s" },
            accounts.len(),
            if accounts.len() == 1 { "" } else { "s" }
        );
        if post(state, &url, json!({ "content": text })).await.is_ok() {
            for c in rest {
                record(state, c, true).await.map_err(|e| e.to_string())?;
            }
        }
    }
    let mut result = json!({ "posted": posted, "failed": failed, "summarised": rest.len() });
    if medium_baseline > 0 {
        result["medium_baseline"] = json!(medium_baseline);
    }
    Ok(result)
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// Posts each account created since registration notices were switched on, once.
pub async fn send_new_users(state: &AppState, config: &mut Config) -> Result<Value, String> {
    let url = match usable_webhook(state).await {
        Ok(u) => u,
        Err(why) => return Ok(json!({ "skipped": why })),
    };
    if !config.alert_new_users {
        return Ok(json!({ "skipped": "off" }));
    }
    let Some(baseline) = config.new_users_baseline_at else {
        config.new_users_baseline_at = Some(Utc::now());
        save_config(&state.db, config)
            .await
            .map_err(|e| e.to_string())?;
        return Ok(json!({ "baseline": true }));
    };
    #[allow(clippy::type_complexity)]
    let joined: Vec<(
        Uuid,
        DateTime<Utc>,
        Option<String>,
        Option<String>,
        Option<String>,
        i64,
    )> = sqlx::query_as(
        "SELECT a.id, a.created_at, s.name,
                    (SELECT COALESCE(cn.name, c.corporation_id::text) FROM characters c
                     LEFT JOIN eve_entity_names cn ON cn.id = c.corporation_id
                     WHERE c.account_id = a.id ORDER BY c.is_main DESC LIMIT 1),
                    (SELECT an.name FROM characters c
                     JOIN eve_entity_names an ON an.id = c.alliance_id
                     WHERE c.account_id = a.id ORDER BY c.is_main DESC LIMIT 1),
                    (SELECT COUNT(*) FROM characters c WHERE c.account_id = a.id)
             FROM accounts a LEFT JOIN states s ON s.id = a.state_id
             WHERE a.created_at > $1 AND a.kind = 'eve' ORDER BY a.created_at",
    )
    .bind(baseline)
    .fetch_all(&state.db)
    .await
    .map_err(|e| e.to_string())?;
    let keys: Vec<String> = joined.iter().map(|j| new_user_key(j.0)).collect();
    let sent: HashSet<String> =
        sqlx::query_scalar("SELECT key FROM reporter_alerts_sent WHERE key = ANY($1)")
            .bind(&keys)
            .fetch_all(&state.db)
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .collect();
    let (mut posted, mut failed) = (0, 0);
    let todo: Vec<_> = joined
        .into_iter()
        .filter(|j| !sent.contains(&new_user_key(j.0)))
        .take(MAX_POSTS)
        .collect();
    for (n, (account, created, state_name, corp, alliance, count)) in todo.into_iter().enumerate() {
        if n > 0 {
            tokio::time::sleep(PAUSE).await;
        }
        let name = escape_alert(&who(state, account).await);
        let mut lines = Vec::new();
        if let Some(corp) = corp {
            lines.push(format!("**Corporation:** {}", escape_alert(&corp)));
        }
        if let Some(alliance) = alliance {
            lines.push(format!("**Alliance:** {}", escape_alert(&alliance)));
        }
        lines.push(format!(
            "**State:** {}",
            escape_alert(state_name.as_deref().unwrap_or("–"))
        ));
        lines.push(format!("**Characters:** {count}"));
        lines.push(format!("**Registered:** <t:{}:f>", created.timestamp()));
        lines.push("Report items post separately once the checks find something.".into());
        let embed = json!({
            "title": format!("Registered: {name}").chars().take(256).collect::<String>(),
            "url": report_url(state, account),
            "description": lines.join("\n"),
            "color": BLUE,
            "footer": { "text": "New registration" },
        });
        match post(state, &url, json!({ "embeds": [embed] })).await {
            Ok(()) => {
                sqlx::query(
                    "INSERT INTO reporter_alerts_sent (key, account_id, pattern_key, text)
                     VALUES ($1, $2, 'new-user', $3) ON CONFLICT (key) DO NOTHING",
                )
                .bind(new_user_key(account))
                .bind(account)
                .bind(format!("{name} registered"))
                .execute(&state.db)
                .await
                .map_err(|e| e.to_string())?;
                posted += 1;
            }
            Err(e) => {
                tracing::warn!(error = %e, "Reporter: registration notice failed");
                failed += 1;
            }
        }
    }
    Ok(json!({ "posted": posted, "failed": failed }))
}

/// Records every High and Medium item in this run's reports, for the digest. The first time,
/// everything is the baseline, so the first digest isn't the whole backlog.
pub async fn track_items(state: &AppState, reports: &[(Uuid, Report)]) -> Result<Value, String> {
    let db = &state.db;
    let first_time: bool =
        sqlx::query_scalar("SELECT NOT EXISTS (SELECT 1 FROM reporter_items_seen)")
            .fetch_one(db)
            .await
            .map_err(|e| e.to_string())?;
    let now = Utc::now();
    let mut tracked = 0;
    let mut new = 0u64;
    for (account, report) in reports {
        for i in report
            .items
            .iter()
            .filter(|i| i.severity == "high" || i.severity == "medium")
        {
            tracked += 1;
            let inserted = sqlx::query_scalar::<_, bool>(
                "INSERT INTO reporter_items_seen (key, account_id, pattern_key, severity, text,
                                                  first_seen, last_seen, baseline)
                 VALUES ($1, $2, $3, $4, $5, $6, $6, $7)
                 ON CONFLICT (key) DO UPDATE SET last_seen = EXCLUDED.last_seen,
                     severity = EXCLUDED.severity, text = EXCLUDED.text
                 RETURNING (xmax = 0)",
            )
            .bind(item_key(*account, &i.pattern, &i.names))
            .bind(account)
            .bind(&i.pattern)
            .bind(i.severity)
            .bind(alert_line(i.severity, report.applicant))
            .bind(now)
            .bind(first_time)
            .fetch_one(db)
            .await
            .map_err(|e| e.to_string())?;
            if inserted && !first_time {
                new += 1;
            }
        }
    }
    sqlx::query("DELETE FROM reporter_items_seen WHERE last_seen < $1")
        .bind(now - Duration::days(DIGEST_KEEP_DAYS))
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    // Stamp the run even when there are no items, so the digest knows a run happened.
    Ok(json!({ "tracked": tracked, "new": new }))
}

fn period(digest: &str) -> Option<Duration> {
    match digest {
        "daily" => Some(Duration::days(1)),
        "weekly" => Some(Duration::days(7)),
        _ => None,
    }
}

/// Posts the digest if it's due (or `force`). Returns what happened.
pub async fn send_digest(state: &AppState, force: bool) -> Result<String, String> {
    let mut config = super::load_config(&state.db)
        .await
        .map_err(|e| e.to_string())?;
    let url = match usable_webhook(state).await {
        Ok(u) => u,
        Err(_) => return Ok("No valid Discord webhook is set.".into()),
    };
    let now = Utc::now();
    let p = period(&config.digest);
    if !force {
        let Some(p) = p else {
            return Ok("The digest is off.".into());
        };
        // A little early still counts as due.
        if config
            .digest_sent_at
            .is_some_and(|t| now - t < p - Duration::hours(2))
        {
            return Ok("Not due yet.".into());
        }
    }
    let Some(last_run) = config.last_run_at else {
        return Ok("No check run yet; the digest starts after the next one.".into());
    };
    let since = config
        .digest_sent_at
        .unwrap_or_else(|| now - p.unwrap_or(Duration::days(1)));
    let rows: Vec<(Uuid, String, String, DateTime<Utc>, DateTime<Utc>, bool)> = sqlx::query_as(
        "SELECT account_id, severity, text, first_seen, last_seen, baseline
         FROM reporter_items_seen WHERE last_seen >= $1 ORDER BY first_seen",
    )
    .bind(since)
    .fetch_all(&state.db)
    .await
    .map_err(|e| e.to_string())?;
    // Items in the latest run are current; seen since `since` but not in it have cleared.
    let latest = rows.iter().map(|r| r.4).max();
    let current = |r: &&(Uuid, String, String, DateTime<Utc>, DateTime<Utc>, bool)| {
        Some(r.4) == latest && r.3 > since && !r.5
    };
    let high: Vec<_> = rows
        .iter()
        .filter(current)
        .filter(|r| r.1 == "high")
        .collect();
    let medium: Vec<_> = rows
        .iter()
        .filter(current)
        .filter(|r| r.1 == "medium")
        .collect();
    let mut cleared: Vec<_> = rows.iter().filter(|r| Some(r.4) != latest).collect();
    cleared.sort_by_key(|r| std::cmp::Reverse(r.4));
    let _ = last_run;

    let mut lines: Vec<String> = Vec::new();
    for (title, rows, link) in [
        ("New High", &high, true),
        ("New Medium", &medium, true),
        ("Cleared (reviewed, or no longer found)", &cleared, false),
    ] {
        if rows.is_empty() {
            continue;
        }
        lines.push(format!("**{title} ({})**", rows.len()));
        for r in rows.iter().take(DIGEST_LINES) {
            let name = escape_alert(&who(state, r.0).await);
            let name = if link {
                format!("[{name}]({})", report_url(state, r.0))
            } else {
                format!("**{name}**")
            };
            // Count and a link only. The stored sentence can quote player text or conclude.
            lines.push(format!("• {name}"));
        }
        if rows.len() > DIGEST_LINES {
            lines.push(format!("…and {} more", rows.len() - DIGEST_LINES));
        }
        lines.push(String::new());
    }
    let mut description = if lines.is_empty() {
        "Nothing new since the last digest.".to_string()
    } else {
        lines.join("\n").trim().to_string()
    };
    if description.chars().count() > 4000 {
        let cut: String = description.chars().take(3990).collect();
        description = format!(
            "{}\n…",
            cut.rsplit_once('\n').map(|(a, _)| a).unwrap_or(&cut)
        );
    }
    let (accounts, h, m): (i64, i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COALESCE(SUM(high), 0)::bigint, COALESCE(SUM(medium), 0)::bigint
         FROM reporter_summaries WHERE high > 0 OR medium > 0",
    )
    .fetch_one(&state.db)
    .await
    .map_err(|e| e.to_string())?;
    let embed = json!({
        "title": format!("Sovrel checks digest since {} UTC", since.format("%b %-d, %H:%M")),
        "url": format!("{}/leadership/members", state.config.public_url.trim_end_matches('/')),
        "description": description,
        "color": 0x375A7F,
        "footer": { "text": format!("{accounts} accounts to review · {h} High · {m} Medium") },
    });
    post(state, &url, json!({ "embeds": [embed] })).await?;
    config.digest_sent_at = Some(now);
    save_config(&state.db, &config)
        .await
        .map_err(|e| e.to_string())?;
    Ok("Digest sent.".into())
}

/// A test message, for the settings page.
pub async fn send_test(state: &AppState) -> Result<String, String> {
    let url = usable_webhook(state)
        .await
        .map_err(|_| "No valid Discord webhook is set (https://discord.com/api/webhooks/...).")?;
    post(
        state,
        &url,
        json!({ "content": "Sovrel checks test message: new High and Medium report items and new registrations will post here, once each, with a link to the report." }),
    )
    .await?;
    Ok("Test message sent.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webhook_dedup_keys_match_sha256_vectors() {
        // Keys that decide whether a Discord webhook already posted this item.
        let account = Uuid::parse_str("01936a4e-7c2a-7a1e-8b3c-5d6e7f8091a2").unwrap();
        assert_eq!(
            item_key(
                account,
                "shared_mail",
                &["Zed".into(), "Ann".into(), String::new()]
            ),
            "94c3913e0bb1770af154693e5ad7e1190b2ab52b9ff0b1d75d4da5274c57a899"
        );
        assert_eq!(
            new_user_key(account),
            "35ebc842d86f8c40e1fb01ff6dafa27305baeb8659d5170bacd086b77bd72361"
        );
    }

    #[test]
    fn webhooks_and_escaping() {
        assert!(valid_webhook("https://discord.com/api/webhooks/1/abc"));
        assert!(!valid_webhook("http://discord.com/api/webhooks/1/abc"));
        assert!(!valid_webhook("https://evil.com/api/webhooks/1/abc"));
        assert!(!valid_webhook(
            "https://discord.com.evil.com/api/webhooks/1"
        ));
        assert_eq!(escape_markdown("a*b_[x]"), r"a\*b\_\[x\]");
        assert!(!escape_alert("see http://evil.example/x").contains("://"));
        assert_eq!(
            super::super::webhook_id_suffix("https://discord.com/api/webhooks/123456789/secret"),
            Some("456789".into())
        );
    }

    #[test]
    fn keys_ignore_name_order_and_case() {
        let a = Uuid::nil();
        assert_eq!(
            item_key(a, "p", &["B".into(), "a".into()]),
            item_key(a, "p", &["A".into(), "b".into()])
        );
    }
}
