//! The client address rate limits and caps key on (design D4, *Client address*), and a small
//! token-bucket rate limiter.

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Request};
use ipnet::IpNet;
use tartan_forge::Clock;

use crate::gateway::GatewayState;

/// Default hard upper bound on keys tracked by a [`RateLimiter`].
const DEFAULT_MAX_BUCKETS: usize = 100_000;

/// Axum extractor for the request's bucketed client address (design D4, *Client address*).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientIp(pub String);

impl FromRequestParts<GatewayState> for ClientIp {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &GatewayState,
    ) -> Result<Self, Self::Rejection> {
        let peer = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|info| info.0.ip());
        Ok(Self(bucket(client_ip(
            peer,
            &parts.headers,
            &state.access.config.trusted_proxies,
        ))))
    }
}

/// The client address of a request: the peer, or, when the peer is a trusted proxy, the
/// right-most `X-Forwarded-For` address that is not one. IPv6 addresses are bucketed by /64.
pub fn client_address<B>(request: &Request<B>, trusted: &[IpNet]) -> String {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip());
    bucket(client_ip(peer, request.headers(), trusted))
}

/// The client IP address (design D4): `X-Forwarded-For` counts only when `peer` is trusted.
pub fn client_ip(peer: Option<IpAddr>, headers: &HeaderMap, trusted: &[IpNet]) -> Option<IpAddr> {
    let peer = peer?;
    let is_trusted = |ip: &IpAddr| trusted.iter().any(|net| net.contains(ip));
    if !is_trusted(&peer) {
        return Some(peer);
    }
    let forwarded: Vec<IpAddr> = headers
        .get_all("x-forwarded-for")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .filter_map(|entry| entry.trim().parse::<IpAddr>().ok())
        .collect();
    forwarded
        .iter()
        .rev()
        .find(|ip| !is_trusted(ip))
        .or_else(|| forwarded.first())
        .copied()
        .or(Some(peer))
}

/// The bucket an address counts in: the address, or its /64 for IPv6.
pub fn bucket(ip: Option<IpAddr>) -> String {
    match ip {
        Some(IpAddr::V4(ip)) => ip.to_string(),
        Some(IpAddr::V6(ip)) => match ip.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => {
                let segments = ip.segments();
                format!(
                    "{:x}:{:x}:{:x}:{:x}::/64",
                    segments[0], segments[1], segments[2], segments[3]
                )
            }
        },
        None => "unknown".to_owned(),
    }
}

struct BucketState {
    entries: HashMap<String, (f64, i64, u64)>,
    seq: u64,
}

/// A token bucket per key: `burst` requests at once, refilled at one per `every_ms`, with a hard
/// capacity cap so rotating keys cannot exhaust memory.
pub struct RateLimiter {
    burst: f64,
    every_ms: f64,
    max_entries: usize,
    clock: Arc<dyn Clock>,
    buckets: Mutex<BucketState>,
}

impl RateLimiter {
    /// A limiter allowing `burst` at once and one more every `every_ms` milliseconds.
    pub fn new(burst: u32, every_ms: u64, clock: Arc<dyn Clock>) -> Self {
        Self::with_max_entries(burst, every_ms, DEFAULT_MAX_BUCKETS, clock)
    }

    /// A limiter with an explicit hard cap on tracked keys.
    pub fn with_max_entries(
        burst: u32,
        every_ms: u64,
        max_entries: usize,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            burst: f64::from(burst),
            every_ms: every_ms as f64,
            max_entries: max_entries.max(1),
            clock,
            buckets: Mutex::new(BucketState {
                entries: HashMap::new(),
                seq: 0,
            }),
        }
    }

    /// Takes one request for `key`: `Ok` when allowed, else the seconds until the next one.
    pub fn take(&self, key: &str) -> Result<(), u64> {
        let now = self.clock.now_ms();
        let mut state = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        state.seq = state.seq.wrapping_add(1);
        let seq = state.seq;

        if !state.entries.contains_key(key) && state.entries.len() >= self.max_entries {
            // Full buckets carry no information; drop them first.
            let (burst, every) = (self.burst, self.every_ms);
            state
                .entries
                .retain(|_, (tokens, at, _)| *tokens + (now - *at).max(0) as f64 / every < burst);
            // If rotating keys still saturate capacity, evict the least-recently-used batch.
            if state.entries.len() >= self.max_entries {
                let target_len = self.max_entries - (self.max_entries / 10).max(1);
                let to_evict = state.entries.len().saturating_sub(target_len);
                let mut order: Vec<(u64, String)> = state
                    .entries
                    .iter()
                    .map(|(k, (_, _, last_seq))| (*last_seq, k.clone()))
                    .collect();
                if to_evict < order.len() {
                    order.select_nth_unstable_by_key(to_evict, |(s, _)| *s);
                }
                for (_, victim) in order.into_iter().take(to_evict) {
                    state.entries.remove(&victim);
                }
            }
        }

        let (tokens, at, last_seq) = state
            .entries
            .entry(key.to_owned())
            .or_insert((self.burst, now, seq));
        let refilled = (*tokens + (now - *at).max(0) as f64 / self.every_ms).min(self.burst);
        *at = now;
        *last_seq = seq;
        if refilled >= 1.0 {
            *tokens = refilled - 1.0;
            Ok(())
        } else {
            *tokens = refilled;
            Err(((1.0 - refilled) * self.every_ms / 1000.0).ceil().max(1.0) as u64)
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.buckets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .len()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicI64, Ordering};

    use super::*;

    #[derive(Debug, Default)]
    struct Fixed(AtomicI64);

    impl Clock for Fixed {
        fn now_ms(&self) -> i64 {
            self.0.load(Ordering::SeqCst)
        }

        fn offset_ms(&self) -> i64 {
            0
        }
    }

    fn headers(values: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append("x-forwarded-for", value.parse().expect("header"));
        }
        headers
    }

    fn ip(text: &str) -> IpAddr {
        text.parse().expect("ip")
    }

    #[test]
    fn forwarded_addresses_count_only_from_trusted_proxies() {
        let trusted: Vec<IpNet> = vec!["127.0.0.1/32".parse().expect("net")];
        // An untrusted peer's header is ignored.
        assert_eq!(
            client_ip(
                Some(ip("203.0.113.9")),
                &headers(&["198.51.100.1"]),
                &trusted
            ),
            Some(ip("203.0.113.9"))
        );
        // Behind a trusted proxy, the right-most untrusted address.
        assert_eq!(
            client_ip(
                Some(ip("127.0.0.1")),
                &headers(&["198.51.100.1, 203.0.113.7", "127.0.0.1"]),
                &trusted
            ),
            Some(ip("203.0.113.7"))
        );
        // Only trusted addresses: the left-most valid one.
        assert_eq!(
            client_ip(Some(ip("127.0.0.1")), &headers(&["127.0.0.1"]), &trusted),
            Some(ip("127.0.0.1"))
        );
        // No header, or a malformed one: the peer.
        assert_eq!(
            client_ip(Some(ip("127.0.0.1")), &headers(&["nonsense"]), &trusted),
            Some(ip("127.0.0.1"))
        );
        assert_eq!(
            bucket(Some(ip("2001:db8:1:2:3:4:5:6"))),
            "2001:db8:1:2::/64"
        );
        assert_eq!(bucket(Some(ip("::ffff:10.0.0.5"))), "10.0.0.5");
    }

    #[test]
    fn buckets_refill() {
        let clock = Arc::new(Fixed::default());
        let limiter = RateLimiter::new(2, 1000, clock.clone());
        assert!(limiter.take("a").is_ok());
        assert!(limiter.take("a").is_ok());
        assert_eq!(limiter.take("a"), Err(1));
        assert!(limiter.take("b").is_ok(), "buckets are per key");
        clock.0.store(1000, Ordering::SeqCst);
        assert!(limiter.take("a").is_ok());
        assert!(limiter.take("a").is_err());
    }

    #[test]
    fn buckets_enforce_hard_capacity_under_rotating_keys() {
        let clock = Arc::new(Fixed::default());
        let limiter = RateLimiter::with_max_entries(5, 60_000, 16, clock);
        for i in 0..200 {
            assert!(limiter.take(&format!("ip-{i}")).is_ok());
            assert!(
                limiter.len() <= 16,
                "exceeded max capacity: {}",
                limiter.len()
            );
        }
    }
}
