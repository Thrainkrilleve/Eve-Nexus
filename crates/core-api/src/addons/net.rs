// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! An add-on's `fetch`: the network, only to the hosts the admin approved.
//!
//! - `https` on port 443 to a host named in `network.hosts`, exactly (no subdomains, no IP
//!   addresses).
//! - Public addresses only: the name is looked up, every address checked, and the connection
//!   pinned to the first, so a second lookup can't move it onto a private network.
//! - No redirects followed: a 3xx comes back to the add-on as it is.
//! - 1 MB per request body, 5 MB per answer, 10 seconds per call, [`PER_MINUTE`] calls a minute
//!   per add-on.
//! - Calls to ESI share Sovrel's error budget: they are refused while it is low, and each
//!   answer's error-limit headers (or a 420) count for Sovrel's own calls too.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use url::Url;
use uuid::Uuid;

use esi_engine::rate_limit::RateLimitTracker;

use super::runtime::{HttpRequest, HttpResponse};
use crate::oidc::manifest::public_ip;

pub const PER_MINUTE: u32 = 600;
const ESI_HOST: &str = "esi.evetech.net";
/// Add-on calls to ESI stop while this many errors or fewer are left in ESI's window (100 a
/// minute per IP, and a 420 bans the server's IP). Sovrel's own calls go on down to 10, so a
/// failing add-on can't get the server banned or starve Sovrel.
const ESI_ERROR_FLOOR: u32 = 50;
const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_BODY: usize = 1024 * 1024;
const MAX_ANSWER: usize = 5 * 1024 * 1024;
const MAX_HEADERS: usize = 50;
const MAX_HEADER_VALUE: usize = 8 * 1024;
/// Headers Sovrel sets itself, or that would change how the request is framed.
const SET_BY_SOVREL: [&str; 8] = [
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "upgrade",
    "te",
    "trailer",
    "proxy-authorization",
];

/// Takes one call from the add-on's allowance for this minute.
fn take_one(addon: Uuid) -> bool {
    static CALLS: OnceLock<Mutex<HashMap<Uuid, (Instant, u32)>>> = OnceLock::new();
    let mut calls = CALLS
        .get_or_init(Mutex::default)
        .lock()
        .expect("fetch count lock");
    let now = Instant::now();
    let entry = calls.entry(addon).or_insert((now, 0));
    if now.duration_since(entry.0) >= Duration::from_secs(60) {
        *entry = (now, 0);
    }
    entry.1 += 1;
    entry.1 <= PER_MINUTE
}

/// Checks the address against the approved hosts. Returns the URL and its host.
pub fn check_url(raw: &str, hosts: &[String]) -> Result<(Url, String), String> {
    let url = Url::parse(raw).map_err(|_| format!("'{raw}' isn't a valid address"))?;
    if url.scheme() != "https" {
        return Err("Only https addresses can be fetched".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Addresses can't carry a user name or password".into());
    }
    if url.port().is_some_and(|p| p != 443) {
        return Err("Only port 443 can be fetched".into());
    }
    let Some(url::Host::Domain(host)) = url.host() else {
        return Err("Fetch a host name, not an IP address".into());
    };
    let host = host.to_string();
    if !hosts.contains(&host) {
        return Err(format!(
            "{host} isn't one of this add-on's approved hosts ({})",
            if hosts.is_empty() {
                "it has none".to_string()
            } else {
                hosts.join(", ")
            }
        ));
    }
    Ok((url, host))
}

pub async fn fetch(
    addon: Uuid,
    slug: &str,
    hosts: &[String],
    esi_limiter: &RateLimitTracker,
    req: HttpRequest,
) -> Result<HttpResponse, String> {
    let (url, host) = check_url(&req.url, hosts)?;
    let esi = host == ESI_HOST;
    if esi && let Some(wait) = esi_limiter.error_budget_below(ESI_ERROR_FLOOR).await {
        return Err(format!(
            "ESI's error limit is nearly used up; ESI calls are paused for {} seconds",
            wait.as_secs().max(1)
        ));
    }
    let method = match req.method.to_ascii_uppercase().as_str() {
        "GET" => reqwest::Method::GET,
        "HEAD" => reqwest::Method::HEAD,
        "POST" => reqwest::Method::POST,
        "PUT" => reqwest::Method::PUT,
        "PATCH" => reqwest::Method::PATCH,
        "DELETE" => reqwest::Method::DELETE,
        other => return Err(format!("Method '{other}' can't be used")),
    };
    if req.body.len() > MAX_BODY {
        return Err("The request body is over 1 MB".into());
    }
    if req.headers.len() > MAX_HEADERS {
        return Err(format!("At most {MAX_HEADERS} headers"));
    }
    let mut headers = reqwest::header::HeaderMap::new();
    for (name, value) in &req.headers {
        let lower = name.to_ascii_lowercase();
        if SET_BY_SOVREL.contains(&lower.as_str()) {
            continue;
        }
        if value.len() > MAX_HEADER_VALUE {
            return Err(format!("Header '{name}' is too long"));
        }
        let (Ok(n), Ok(v)) = (
            reqwest::header::HeaderName::from_bytes(lower.as_bytes()),
            reqwest::header::HeaderValue::from_str(value),
        ) else {
            return Err(format!("Header '{name}' isn't valid"));
        };
        headers.append(n, v);
    }
    if !take_one(addon) {
        return Err(format!(
            "More than {PER_MINUTE} fetches this minute; try again shortly"
        ));
    }

    let addrs: Vec<SocketAddr> =
        tokio::time::timeout(TIMEOUT, tokio::net::lookup_host((host.as_str(), 443)))
            .await
            .map_err(|_| format!("Looking up {host} took too long"))?
            .map_err(|_| format!("Couldn't find {host}"))?
            .collect();
    let Some(addr) = addrs.first().copied() else {
        return Err(format!("Couldn't find {host}"));
    };
    if addrs.iter().any(|a| !public_ip(a.ip())) {
        return Err(format!(
            "{host} points at a private network address; add-ons only reach public addresses"
        ));
    }
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(TIMEOUT)
        .resolve(&host, addr)
        .user_agent(format!(
            "Sovrel/{} add-on {slug}",
            env!("CARGO_PKG_VERSION")
        ))
        .build()
        .map_err(|_| "The network isn't available right now".to_string())?;
    let mut resp = client
        .request(method, url)
        .headers(headers)
        .body(req.body)
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                format!("{host} didn't answer within 10 seconds")
            } else {
                format!("Couldn't reach {host}")
            }
        })?;
    let status = resp.status().as_u16();
    if esi {
        esi_limiter.record_error_limit(status, resp.headers()).await;
    }
    let headers = resp
        .headers()
        .iter()
        .filter_map(|(n, v)| Some((n.as_str().to_string(), v.to_str().ok()?.to_string())))
        .collect();
    let mut body = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|_| format!("The answer from {host} broke off"))?
    {
        body.extend_from_slice(&chunk);
        if body.len() > MAX_ANSWER {
            return Err(format!("The answer from {host} is over 5 MB"));
        }
    }
    Ok(HttpResponse {
        status,
        headers,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_approved_https_hosts_pass() {
        let hosts = vec!["esi.evetech.net".to_string()];
        assert!(check_url("https://esi.evetech.net/latest/status/", &hosts).is_ok());
        assert!(check_url("https://ESI.evetech.net/x", &hosts).is_ok());
        assert!(check_url("https://esi.evetech.net:443/x", &hosts).is_ok());
        for bad in [
            "http://esi.evetech.net/",
            "https://esi.evetech.net:8443/",
            "https://evil.esi.evetech.net/",
            "https://esi.evetech.net.evil.com/",
            "https://user:pw@esi.evetech.net/",
            "https://1.1.1.1/",
            "https://[::1]/",
            "https://zkillboard.com/",
            "not a url",
        ] {
            assert!(check_url(bad, &hosts).is_err(), "{bad}");
        }
        assert!(check_url("https://esi.evetech.net/", &[]).is_err());
    }

    #[test]
    fn the_allowance_runs_out() {
        let id = Uuid::new_v4();
        for _ in 0..PER_MINUTE {
            assert!(take_one(id));
        }
        assert!(!take_one(id));
        assert!(take_one(Uuid::new_v4()));
    }
}
