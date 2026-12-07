// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Trusted-proxy aware client IP resolution.
//!
//! Forwarding headers (`CF-Connecting-IP`, `X-Forwarded-For`, `X-Real-IP`, `X-Forwarded-Proto`)
//! are only honoured when the TCP peer is a trusted hop: an address in `TRUSTED_PROXIES`, or
//! (with `TRUST_CLOUDFLARE_IPS=true`) a published Cloudflare edge range. Anything else uses the
//! socket address, so clients cannot spoof the IPs written to audit and consent logs.
//!
//! `CF-Connecting-IP` is used only when the peer is a published Cloudflare address, loopback,
//! or `CF_HEADER_PEERS` (the tunnel connector). Caddy is a trusted proxy for `X-Forwarded-For`
//! and must not be able to choose the client address with the Cloudflare header.

use crate::AppState;
use axum::{
    extract::{ConnectInfo, FromRequestParts},
    http::{HeaderMap, request::Parts},
};
use std::{
    convert::Infallible,
    net::{IpAddr, SocketAddr},
    str::FromStr,
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

static UNRESOLVED_CLIENT_IP: AtomicBool = AtomicBool::new(false);

/// Logged once at startup. A missing client IP is throttled, but every such request shares
/// one bucket, so a proxy that hides the visitor collapses the per-IP limits.
pub fn warn_shared_unknown_bucket() {
    tracing::warn!(
        "Requests whose client IP cannot be resolved share one rate-limit bucket. \
         If a proxy sits in front of Sovrel, set TRUSTED_PROXIES to that proxy so each visitor is limited on their own."
    );
}

pub fn note_unresolved_client_ip() {
    if !UNRESOLVED_CLIENT_IP.swap(true, Ordering::Relaxed) {
        tracing::warn!(
            "A request arrived with no client IP. Every such request shares one rate-limit bucket. \
             The server is not seeing the TCP peer, or the proxy is not listed in TRUSTED_PROXIES."
        );
    }
}

pub fn unresolved_client_ip_seen() -> bool {
    UNRESOLVED_CLIENT_IP.load(Ordering::Relaxed)
}

/// Cloudflare's published edge ranges (https://www.cloudflare.com/ips/), used until the first
/// successful refresh and whenever a refresh fails.
const CLOUDFLARE_BUILTIN: &[&str] = &[
    "173.245.48.0/20",
    "103.21.244.0/22",
    "103.22.200.0/22",
    "103.31.4.0/22",
    "141.101.64.0/18",
    "108.162.192.0/18",
    "190.93.240.0/20",
    "188.114.96.0/20",
    "197.234.240.0/22",
    "198.41.128.0/17",
    "162.158.0.0/15",
    "104.16.0.0/13",
    "104.24.0.0/14",
    "172.64.0.0/13",
    "131.0.72.0/22",
    "2400:cb00::/32",
    "2606:4700::/32",
    "2803:f800::/32",
    "2405:b500::/32",
    "2405:8100::/32",
    "2a06:98c0::/29",
    "2c0f:f248::/32",
];
const CLOUDFLARE_IPS_V4: &str = "https://www.cloudflare.com/ips-v4";
const CLOUDFLARE_IPS_V6: &str = "https://www.cloudflare.com/ips-v6";

/// A CIDR block such as `10.0.0.0/8` or `2606:4700::/32`. A bare address is a /32 or /128.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpNet {
    addr: IpAddr,
    prefix: u8,
}

impl FromStr for IpNet {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim();
        let (addr_str, prefix_str) = s.split_once('/').unwrap_or((s, ""));
        let addr: IpAddr = addr_str
            .parse()
            .map_err(|_| format!("invalid IP in CIDR '{s}'"))?;
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let prefix = if prefix_str.is_empty() {
            max
        } else {
            prefix_str
                .parse::<u8>()
                .map_err(|_| format!("invalid prefix in CIDR '{s}'"))?
        };
        if prefix > max {
            return Err(format!("prefix too long in CIDR '{s}'"));
        }
        Ok(Self { addr, prefix })
    }
}

impl IpNet {
    pub fn contains(&self, ip: &IpAddr) -> bool {
        match (self.addr, ip.to_canonical()) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(self.prefix))
                    .unwrap_or(0);
                u32::from(net) & mask == u32::from(ip) & mask
            }
            (IpAddr::V6(net), IpAddr::V6(ip)) => {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(self.prefix))
                    .unwrap_or(0);
                u128::from(net) & mask == u128::from(ip) & mask
            }
            _ => false,
        }
    }
}

fn parse_list<'a>(items: impl IntoIterator<Item = &'a str>) -> Vec<IpNet> {
    items
        .into_iter()
        .filter(|s| !s.trim().is_empty())
        .filter_map(|s| s.parse().ok())
        .collect()
}

pub struct ProxyTrust {
    proxies: Vec<IpNet>,
    /// `Some` when TRUST_CLOUDFLARE_IPS=true.
    cloudflare: Option<RwLock<Vec<IpNet>>>,
    /// Extra peers allowed to set `CF-Connecting-IP` (the tunnel connector). Loopback is
    /// always included when Cloudflare trust is on. A generic trusted proxy such as Caddy
    /// is not: it forwards `X-Forwarded-For` and must not be able to pick the client address
    /// with the Cloudflare header.
    cf_header_peers: Vec<IpNet>,
}

impl ProxyTrust {
    pub fn new(
        trusted_proxies: &[String],
        trust_cloudflare: bool,
        cf_header_peers: &[String],
    ) -> Result<Self, String> {
        let proxies = trusted_proxies
            .iter()
            .map(|s| s.parse::<IpNet>())
            .collect::<Result<Vec<_>, _>>()?;
        let cf_header_peers = cf_header_peers
            .iter()
            .map(|s| s.parse::<IpNet>())
            .collect::<Result<Vec<_>, _>>()?;
        let cloudflare =
            trust_cloudflare.then(|| RwLock::new(parse_list(CLOUDFLARE_BUILTIN.iter().copied())));
        Ok(Self {
            proxies,
            cloudflare,
            cf_header_peers,
        })
    }

    fn is_loopback(ip: &IpAddr) -> bool {
        match ip.to_canonical() {
            IpAddr::V4(v4) => v4.is_loopback(),
            IpAddr::V6(v6) => v6.is_loopback(),
        }
    }

    /// `CF-Connecting-IP` is the client only when the TCP peer is Cloudflare itself, this
    /// machine's loopback (an in-process connector), or an address listed in `CF_HEADER_PEERS`
    /// (the split `cloudflared` container).
    fn honors_cf_header(&self, peer: &IpAddr) -> bool {
        if self.cloudflare.is_none() {
            return false;
        }
        if Self::is_loopback(peer) || self.cf_header_peers.iter().any(|n| n.contains(peer)) {
            return true;
        }
        self.cloudflare.as_ref().is_some_and(|cf| {
            cf.read()
                .map(|l| l.iter().any(|n| n.contains(peer)))
                .unwrap_or(false)
        })
    }

    fn is_trusted(&self, ip: &IpAddr) -> bool {
        self.proxies.iter().any(|n| n.contains(ip))
            || self.cloudflare.as_ref().is_some_and(|cf| {
                cf.read()
                    .map(|l| l.iter().any(|n| n.contains(ip)))
                    .unwrap_or(false)
            })
    }

    /// Resolves the originating client address for a request from `peer`.
    pub fn client_ip(&self, peer: IpAddr, headers: &HeaderMap) -> IpAddr {
        let peer = peer.to_canonical();
        if !self.is_trusted(&peer) {
            return peer;
        }

        if self.honors_cf_header(&peer)
            && let Some(ip) = header_ip(headers, "cf-connecting-ip")
        {
            return ip;
        }

        // Walk X-Forwarded-For right to left; the first untrusted hop is the client.
        if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
            let hops: Vec<IpAddr> = xff
                .split(',')
                .filter_map(|h| h.trim().parse::<IpAddr>().ok())
                .map(|ip| ip.to_canonical())
                .collect();
            if let Some(ip) = hops.iter().rev().find(|ip| !self.is_trusted(ip)) {
                return *ip;
            }
            if let Some(first) = hops.first() {
                return *first;
            }
        }

        header_ip(headers, "x-real-ip").unwrap_or(peer)
    }

    /// `X-Forwarded-Proto`, honoured only from a trusted hop.
    pub fn forwarded_proto<'a>(&self, peer: IpAddr, headers: &'a HeaderMap) -> Option<&'a str> {
        if !self.is_trusted(&peer.to_canonical()) {
            return None;
        }
        headers
            .get("x-forwarded-proto")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.split(',').next().unwrap_or(s).trim())
    }

    /// Refreshes Cloudflare's ranges from cloudflare.com every 24h, keeping the last good list.
    pub fn spawn_cloudflare_refresh(self: &Arc<Self>, http: reqwest::Client) {
        if self.cloudflare.is_none() {
            return;
        }
        let this = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                match fetch_cloudflare_ranges(&http).await {
                    Ok(list) if !list.is_empty() => {
                        tracing::info!(ranges = list.len(), "Refreshed Cloudflare IP ranges");
                        if let Some(cf) = &this.cloudflare
                            && let Ok(mut guard) = cf.write()
                        {
                            *guard = list;
                        }
                    }
                    Ok(_) => {
                        tracing::warn!("Cloudflare IP list was empty; keeping previous ranges")
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "Cloudflare IP refresh failed; keeping previous ranges")
                    }
                }
                tokio::time::sleep(Duration::from_secs(24 * 3600)).await;
            }
        });
    }
}

async fn fetch_cloudflare_ranges(http: &reqwest::Client) -> Result<Vec<IpNet>, reqwest::Error> {
    let mut out = Vec::new();
    for url in [CLOUDFLARE_IPS_V4, CLOUDFLARE_IPS_V6] {
        let body = http
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        out.extend(parse_list(body.lines()));
    }
    Ok(out)
}

fn header_ip(headers: &HeaderMap, name: &str) -> Option<IpAddr> {
    headers
        .get(name)?
        .to_str()
        .ok()?
        .trim()
        .parse::<IpAddr>()
        .ok()
        .map(|ip| ip.to_canonical())
}

/// Extractor: the resolved client IP, or `None` when the server was not started with
/// connect-info (e.g. in tests).
#[derive(Debug, Clone, Copy)]
pub struct ClientIp(pub Option<IpAddr>);

impl FromRequestParts<AppState> for ClientIp {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let peer = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(addr)| addr.ip());
        if peer.is_none() {
            note_unresolved_client_ip();
        }
        Ok(ClientIp(
            peer.map(|p| state.proxy_trust.client_ip(p, &parts.headers)),
        ))
    }
}

/// Extractor: the TCP peer address (for edge diagnostics).
#[derive(Debug, Clone, Copy)]
pub struct PeerIp(pub Option<IpAddr>);

impl<S: Send + Sync> FromRequestParts<S> for PeerIp {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(PeerIp(
            parts
                .extensions
                .get::<ConnectInfo<SocketAddr>>()
                .map(|ConnectInfo(addr)| addr.ip()),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut m = HeaderMap::new();
        for (k, v) in pairs {
            m.insert(*k, v.parse().unwrap());
        }
        m
    }
    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn cidr_matching() {
        let n: IpNet = "172.16.0.0/12".parse().unwrap();
        assert!(n.contains(&ip("172.31.255.1")));
        assert!(!n.contains(&ip("172.32.0.1")));
        assert!(n.contains(&ip("::ffff:172.20.0.5"))); // IPv4-mapped IPv6
        let all: IpNet = "0.0.0.0/0".parse().unwrap();
        assert!(all.contains(&ip("8.8.8.8")));
        let v6: IpNet = "2606:4700::/32".parse().unwrap();
        assert!(v6.contains(&ip("2606:4700:1::1")));
        assert!("10.0.0.0/33".parse::<IpNet>().is_err());
        assert!("not-an-ip".parse::<IpNet>().is_err());
    }

    #[test]
    fn untrusted_peer_cannot_spoof() {
        let t = ProxyTrust::new(&["10.0.0.0/8".into()], true, &[]).unwrap();
        let headers = h(&[
            ("x-forwarded-for", "1.2.3.4"),
            ("cf-connecting-ip", "5.6.7.8"),
        ]);
        assert_eq!(t.client_ip(ip("203.0.113.9"), &headers), ip("203.0.113.9"));
        assert_eq!(
            t.forwarded_proto(ip("203.0.113.9"), &h(&[("x-forwarded-proto", "https")])),
            None
        );
    }

    #[test]
    fn caddy_ignores_cf_connecting_ip_and_walks_forwarded_for() {
        // A trusted proxy that is not Cloudflare and not the connector (Caddy).
        let t = ProxyTrust::new(&["172.16.0.0/12".into()], true, &[]).unwrap();
        let headers = h(&[
            ("cf-connecting-ip", "198.51.100.7"),
            ("x-forwarded-for", "9.9.9.9"),
        ]);
        assert_eq!(t.client_ip(ip("172.18.0.3"), &headers), ip("9.9.9.9"));
    }

    #[test]
    fn connector_and_loopback_may_set_cf_connecting_ip() {
        let headers = h(&[("cf-connecting-ip", "198.51.100.7")]);
        let t = ProxyTrust::new(
            &["172.31.250.10/32".into(), "172.31.250.11/32".into()],
            true,
            &["172.31.250.11/32".into()],
        )
        .unwrap();
        assert_eq!(
            t.client_ip(ip("172.31.250.11"), &headers),
            ip("198.51.100.7")
        );
        let loopback = ProxyTrust::new(&["127.0.0.1/32".into()], true, &[]).unwrap();
        assert_eq!(
            loopback.client_ip(ip("127.0.0.1"), &headers),
            ip("198.51.100.7")
        );
        // Caddy is a trusted proxy, so forwarded-for is the client. The Cloudflare header is not.
        assert_eq!(
            t.client_ip(
                ip("172.31.250.10"),
                &h(&[
                    ("cf-connecting-ip", "198.51.100.7"),
                    ("x-forwarded-for", "203.0.113.8")
                ])
            ),
            ip("203.0.113.8")
        );
    }

    #[test]
    fn xff_skips_trusted_hops_and_ignores_spoofed_prefix() {
        let t = ProxyTrust::new(&["10.0.0.0/8".into()], false, &[]).unwrap();
        // Client spoofed "6.6.6.6"; the real client 198.51.100.1 was appended by the proxy.
        let headers = h(&[
            ("x-forwarded-for", "6.6.6.6, 198.51.100.1, 10.0.0.2"),
            ("cf-connecting-ip", "7.7.7.7"),
        ]);
        assert_eq!(t.client_ip(ip("10.0.0.1"), &headers), ip("198.51.100.1"));
    }

    #[test]
    fn cloudflare_edge_trusted_only_when_enabled() {
        let edge = ip("104.16.0.1");
        let headers = h(&[("cf-connecting-ip", "198.51.100.7")]);
        assert_eq!(
            ProxyTrust::new(&[], true, &[])
                .unwrap()
                .client_ip(edge, &headers),
            ip("198.51.100.7")
        );
        assert_eq!(
            ProxyTrust::new(&[], false, &[])
                .unwrap()
                .client_ip(edge, &headers),
            edge
        );
    }
}
