// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! In-memory request throttles (fixed one-minute windows).
//!
//! - [`AccountThrottle`]: per signed-in account, on endpoints where one account could otherwise
//!   make Sovrel spend shared resources (ESI calls, database time) without limit.
//! - [`IpThrottle`]: per client IP, on `/sso/*` and `/discord/*`. OIDC authorize, token,
//!   revocation, and JWKS use their own budgets (see `OIDC_*_PER_MINUTE`). Always on,
//!   whatever sits in front of Sovrel: Cloudflare's free rate limiting is too narrow to rely on.
//!
//! A missing client IP is a key of its own, not a bypass: those requests share one bucket and
//! are throttled. IPv6 addresses share a bucket per /64. A poisoned lock refuses the request
//! (429) instead of serving it. The map has a hard cap: a new key is refused once every slot
//! holds a live window, so rotating keys cannot grow it without bound.
//!
//! State is per process and resets on restart. More than one API process needs a shared
//! limiter before these caps are safe across instances.

use std::{
    collections::HashMap,
    hash::Hash,
    net::{IpAddr, Ipv6Addr},
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

const WINDOW: Duration = Duration::from_secs(60);
/// Live windows kept at once. A new key past this is refused after expired ones are dropped.
const MAX_KEYS: usize = 4096;

/// Collapse an address to the bucket the limiters use. IPv4 is unchanged. IPv6 keeps the
/// network half (/64) so a host cannot mint a fresh budget by flipping the interface id.
pub fn bucket_addr(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => {
            let o = v6.octets();
            IpAddr::V6(Ipv6Addr::new(
                u16::from_be_bytes([o[0], o[1]]),
                u16::from_be_bytes([o[2], o[3]]),
                u16::from_be_bytes([o[4], o[5]]),
                u16::from_be_bytes([o[6], o[7]]),
                0,
                0,
                0,
                0,
            ))
        }
    }
}

pub fn bucket_ip(ip: Option<IpAddr>) -> Option<IpAddr> {
    ip.map(bucket_addr)
}

pub type AccountThrottle = Throttle<Uuid>;
#[cfg_attr(not(test), allow(dead_code))]
pub type IpThrottle = Throttle<IpAddr>;
/// `None` is the bucket for a request whose client IP could not be resolved.
pub type OptionalIpThrottle = Throttle<Option<IpAddr>>;

/// Token and revocation budget. `ip: None` means the address was unknown.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct OidcTokenKey {
    pub client: u64,
    pub ip: Option<IpAddr>,
}

pub fn oidc_token_key(client_id: &str, ip: Option<IpAddr>) -> OidcTokenKey {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(client_id.as_bytes());
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    OidcTokenKey {
        client: u64::from_be_bytes(bytes),
        ip: bucket_ip(ip),
    }
}

/// `/oauth/token` and `/oauth/revoke` must pass both budgets. The per-IP bucket is checked
/// first so a new client id on every request cannot skip the limit or grow the client map.
pub fn allow_oidc_token(
    per_ip: &OptionalIpThrottle,
    per_client: &Throttle<OidcTokenKey>,
    client_id: &str,
    ip: Option<IpAddr>,
) -> bool {
    per_ip.allow(bucket_ip(ip)) && per_client.allow(oidc_token_key(client_id, ip))
}

pub struct Throttle<K> {
    per_minute: u32,
    windows: Mutex<HashMap<K, (Instant, u32)>>,
}

impl<K: Hash + Eq + Copy> Throttle<K> {
    pub fn new(per_minute: u32) -> Self {
        Self {
            per_minute,
            windows: Mutex::new(HashMap::new()),
        }
    }

    /// Counts one request for `key`; false once it has used its allowance this minute.
    pub fn allow(&self, key: K) -> bool {
        self.allow_at(key, Instant::now())
    }

    fn allow_at(&self, account: K, now: Instant) -> bool {
        let Ok(mut windows) = self.windows.lock() else {
            return false;
        };
        if let Some(entry) = windows.get_mut(&account) {
            if now.duration_since(entry.0) >= WINDOW {
                *entry = (now, 0);
            }
            if entry.1 >= self.per_minute {
                return false;
            }
            entry.1 += 1;
            return true;
        }
        if windows.len() >= MAX_KEYS {
            windows.retain(|_, (start, _)| now.duration_since(*start) < WINDOW);
        }
        if windows.len() >= MAX_KEYS {
            return false;
        }
        windows.insert(account, (now, 1));
        true
    }
}

/// Requests per minute one client IP may make to `/sso/*` and `/discord/*`. A sign-in is two
/// requests (start, callback), so this leaves plenty for real use, shared NAT included, while
/// stopping a script from hammering CCP's SSO or the database through Sovrel.
pub const SIGN_IN_PER_MINUTE: u32 = 30;
/// Browser hits on `/oauth/authorize`, separate from the EVE sign-in budget.
pub const OIDC_AUTHORIZE_PER_MINUTE_DEFAULT: u32 = 30;
/// `/oauth/token` and `/oauth/revoke`, per client id and IP. Higher than the browser budget
/// because apps refresh in the background.
pub const OIDC_TOKEN_PER_MINUTE_DEFAULT: u32 = 120;
/// Same endpoints, per IP only. Stops a caller from rotating client ids to dodge the
/// per-client budget and force an Argon2 verify on every request.
pub const OIDC_TOKEN_IP_PER_MINUTE_DEFAULT: u32 = 60;
/// `/oauth/jwks`. Libraries cache this; the cap stops a tight loop.
pub const OIDC_JWKS_PER_MINUTE_DEFAULT: u32 = 60;

pub fn too_many() -> axum::response::Response {
    use axum::{
        http::{StatusCode, header},
        response::IntoResponse,
    };
    (
        StatusCode::TOO_MANY_REQUESTS,
        [(header::RETRY_AFTER, "60")],
        "Too many sign-in requests. Wait a minute and try again.",
    )
        .into_response()
}

/// Middleware for `/sso/*` and `/discord/*`. An unknown client IP shares one bucket instead of
/// skipping the limit.
pub async fn limit_sign_in(
    axum::extract::State(state): axum::extract::State<crate::AppState>,
    crate::client_ip::ClientIp(ip): crate::client_ip::ClientIp,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if !state.sign_in_throttle.allow(bucket_ip(ip)) {
        tracing::warn!(
            client_ip = ip.map(|ip| ip.to_string()).unwrap_or_else(|| "unknown".into()),
            path = %request.uri().path(),
            "Sign-in rate limit hit"
        );
        return too_many();
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_each_account_separately_and_resets() {
        let t = AccountThrottle::new(3);
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let t0 = Instant::now();
        assert!((0..3).all(|_| t.allow_at(a, t0)));
        assert!(!t.allow_at(a, t0 + Duration::from_secs(30)));
        assert!(t.allow_at(b, t0), "other accounts are unaffected");
        assert!(t.allow_at(a, t0 + WINDOW), "new window");
    }

    #[test]
    fn unknown_ip_is_throttled_not_skipped() {
        let t = OptionalIpThrottle::new(1);
        let t0 = Instant::now();
        assert!(t.allow_at(None, t0));
        assert!(!t.allow_at(None, t0), "missing address shares one bucket");
        let known: Option<IpAddr> = Some("198.51.100.1".parse().unwrap());
        assert!(t.allow_at(known, t0));
    }

    #[test]
    fn client_bucket_is_the_sha256_prefix() {
        let key = oidc_token_key("svc_client-vector", None);
        assert_eq!(key.client, 14_521_603_730_295_235_692);
        assert_eq!(key.ip, None);
    }

    #[test]
    fn token_budget_is_per_client_and_address() {
        let t = Throttle::<OidcTokenKey>::new(1);
        let t0 = Instant::now();
        let a = oidc_token_key("svc_a", Some("198.51.100.1".parse().unwrap()));
        let b = oidc_token_key("svc_b", Some("198.51.100.1".parse().unwrap()));
        let unknown = oidc_token_key("svc_a", None);
        assert!(t.allow_at(a, t0));
        assert!(!t.allow_at(a, t0));
        assert!(t.allow_at(b, t0), "another client has its own budget");
        assert!(t.allow_at(unknown, t0));
        assert!(!t.allow_at(unknown, t0));
    }

    #[test]
    fn rotating_client_ids_still_share_the_ip_budget() {
        let per_ip = OptionalIpThrottle::new(2);
        let per_client = Throttle::<OidcTokenKey>::new(100);
        let t0 = Instant::now();
        let ip: IpAddr = "198.51.100.10".parse().unwrap();
        assert!(allow_at_token(
            &per_ip,
            &per_client,
            "svc_one",
            Some(ip),
            t0
        ));
        assert!(allow_at_token(
            &per_ip,
            &per_client,
            "svc_two",
            Some(ip),
            t0
        ));
        assert!(
            !allow_at_token(&per_ip, &per_client, "svc_three", Some(ip), t0),
            "a new client id does not reset the per-IP budget"
        );
        let other: IpAddr = "198.51.100.11".parse().unwrap();
        assert!(allow_at_token(
            &per_ip,
            &per_client,
            "svc_three",
            Some(other),
            t0
        ));
    }

    fn allow_at_token(
        per_ip: &OptionalIpThrottle,
        per_client: &Throttle<OidcTokenKey>,
        client_id: &str,
        ip: Option<IpAddr>,
        now: Instant,
    ) -> bool {
        per_ip.allow_at(bucket_ip(ip), now)
            && per_client.allow_at(oidc_token_key(client_id, ip), now)
    }

    #[test]
    fn ipv6_is_keyed_by_64() {
        let t = OptionalIpThrottle::new(1);
        let t0 = Instant::now();
        let a: IpAddr = "2001:db8:1:1::1".parse().unwrap();
        let b: IpAddr = "2001:db8:1:1::abcd".parse().unwrap();
        let other: IpAddr = "2001:db8:2:1::1".parse().unwrap();
        assert!(t.allow_at(bucket_ip(Some(a)), t0));
        assert!(!t.allow_at(bucket_ip(Some(b)), t0));
        assert!(t.allow_at(bucket_ip(Some(other)), t0));
    }

    #[test]
    fn map_cap_rejects_a_new_key() {
        let t = Throttle::<u32>::new(10);
        let t0 = Instant::now();
        for key in 0..MAX_KEYS as u32 {
            assert!(t.allow_at(key, t0));
        }
        assert!(
            !t.allow_at(u32::MAX, t0),
            "the map does not grow past the cap"
        );
        assert!(t.allow_at(0, t0), "a key already stored still counts");
    }

    #[test]
    fn poisoned_lock_refuses_the_request() {
        let t = Throttle::<u32>::new(10);
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = t.windows.lock().expect("lock");
            panic!("poison");
        }));
        assert!(!t.allow(1), "a poisoned limiter fails closed");
    }

    #[test]
    fn ip_throttle_keys_by_address() {
        let t = IpThrottle::new(1);
        let (a, b): (IpAddr, IpAddr) = (
            "198.51.100.1".parse().unwrap(),
            "2001:db8::1".parse().unwrap(),
        );
        let t0 = Instant::now();
        assert!(t.allow_at(a, t0));
        assert!(!t.allow_at(a, t0));
        assert!(t.allow_at(b, t0));
    }
}
