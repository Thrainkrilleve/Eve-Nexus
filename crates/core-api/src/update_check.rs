// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Update notice for System Health.
//!
//! Once a day Sovrel asks GitHub for the latest Sovrel release, so System Health can say when a
//! newer one exists. The request sends nothing about this install: no ID, version, domain or
//! members. GitHub sees the server's IP address, as with any download. `UPDATE_CHECK=off`
//! turns it off. Nothing is stored; a restart checks again.

use crate::AppState;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::sync::RwLock;
use std::time::Duration;

const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/Thrainkrilleve/Sovrel/releases/latest";
/// Only links to the project's own releases are shown.
const RELEASE_PAGE_PREFIX: &str = "https://github.com/Thrainkrilleve/Sovrel/releases/";
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 3600);
/// Wait after startup, so the first check never slows the boot.
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(60);
const TIMEOUT: Duration = Duration::from_secs(10);
/// Its own User-Agent: the shared HTTP client puts PUBLIC_URL in its User-Agent.
const USER_AGENT: &str = "Sovrel-update-check";

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

static LATEST: RwLock<Option<LatestRelease>> = RwLock::new(None);

#[derive(Clone, Serialize)]
pub struct LatestRelease {
    pub version: String,
    pub url: String,
    pub checked_at: DateTime<Utc>,
}

/// What System Health shows.
#[derive(Serialize)]
pub struct UpdateStatus {
    /// False when UPDATE_CHECK=off.
    pub enabled: bool,
    pub current_version: &'static str,
    /// None until the first check succeeds.
    pub latest: Option<LatestRelease>,
    pub update_available: bool,
}

pub fn status(enabled: bool) -> UpdateStatus {
    let latest = if enabled {
        LATEST.read().ok().and_then(|l| l.clone())
    } else {
        None
    };
    let update_available = latest
        .as_ref()
        .is_some_and(|l| is_newer(&l.version, CURRENT_VERSION));
    UpdateStatus {
        enabled,
        current_version: CURRENT_VERSION,
        latest,
        update_available,
    }
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

/// Starts the daily check. Does nothing when UPDATE_CHECK=off.
pub fn spawn(state: &AppState) {
    if !state.config.update_check {
        return;
    }
    let client = match reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .https_only(true)
        .redirect(reqwest::redirect::Policy::limited(3))
        .timeout(TIMEOUT)
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(error = %e, "Update check client could not be built; update check is off");
            return;
        }
    };
    tokio::spawn(async move {
        tokio::time::sleep(FIRST_CHECK_DELAY).await;
        let mut tick = tokio::time::interval(CHECK_INTERVAL);
        loop {
            tick.tick().await;
            match fetch_latest(&client).await {
                Ok(Some(latest)) => {
                    if is_newer(&latest.version, CURRENT_VERSION) {
                        tracing::info!(
                            latest = %latest.version,
                            current = CURRENT_VERSION,
                            "A newer Sovrel release is available"
                        );
                    }
                    if let Ok(mut slot) = LATEST.write() {
                        *slot = Some(latest);
                    }
                }
                Ok(None) => {}
                Err(e) => tracing::debug!(error = %e, "Update check failed"),
            }
        }
    });
}

async fn fetch_latest(client: &reqwest::Client) -> Result<Option<LatestRelease>, reqwest::Error> {
    let release: GithubRelease = client
        .get(LATEST_RELEASE_URL)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(to_latest(release, Utc::now()))
}

/// Keeps only a published, stable release with a plain version and a link to the project's
/// own release page.
fn to_latest(release: GithubRelease, now: DateTime<Utc>) -> Option<LatestRelease> {
    if release.draft || release.prerelease || !release.html_url.starts_with(RELEASE_PAGE_PREFIX) {
        return None;
    }
    let version = release
        .tag_name
        .strip_prefix('v')
        .unwrap_or(&release.tag_name);
    parse_version(version)?;
    Some(LatestRelease {
        version: version.to_string(),
        url: release.html_url,
        checked_at: now,
    })
}

/// `major.minor.patch`, digits only.
fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let mut parts = v.split('.');
    let mut next = || -> Option<u64> {
        let p = parts.next()?;
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        p.parse().ok()
    };
    let parsed = (next()?, next()?, next()?);
    parts.next().is_none().then_some(parsed)
}

fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, url: &str) -> GithubRelease {
        GithubRelease {
            tag_name: tag.into(),
            html_url: url.into(),
            draft: false,
            prerelease: false,
        }
    }

    #[test]
    fn compares_versions_numerically() {
        assert!(is_newer("0.2.10", "0.2.9"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(!is_newer("0.2.1", "0.2.1"));
        assert!(!is_newer("0.2.0", "0.2.1"));
        assert!(!is_newer("0.3.0-rc1", "0.2.1"));
        assert!(!is_newer("0.3", "0.2.1"));
    }

    #[test]
    fn keeps_only_project_releases() {
        let now = Utc::now();
        let ok = to_latest(
            release(
                "v0.3.0",
                "https://github.com/Thrainkrilleve/Sovrel/releases/tag/v0.3.0",
            ),
            now,
        )
        .expect("a normal release is kept");
        assert_eq!(ok.version, "0.3.0");

        assert!(
            to_latest(
                release("v0.3.0", "https://evil.example/releases/tag/v0.3.0"),
                now
            )
            .is_none()
        );
        assert!(
            to_latest(
                release(
                    "v0.3.0",
                    "https://github.com/Thrainkrilleve/Sovrel.evil/releases/x"
                ),
                now
            )
            .is_none()
        );
        assert!(
            to_latest(
                release(
                    "latest",
                    "https://github.com/Thrainkrilleve/Sovrel/releases/tag/latest"
                ),
                now
            )
            .is_none()
        );
        let mut pre = release(
            "v0.3.0",
            "https://github.com/Thrainkrilleve/Sovrel/releases/tag/v0.3.0",
        );
        pre.prerelease = true;
        assert!(to_latest(pre, now).is_none());
    }

    #[test]
    fn disabled_shows_nothing() {
        let s = status(false);
        assert!(!s.enabled && s.latest.is_none() && !s.update_available);
    }
}
