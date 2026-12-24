//! Standard Webhooks signing and the only outbound path for challenges and event deliveries.
//! No recipient-provided URL, response body or transport error is logged.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use hmac::{Hmac, Mac};
use reqwest::{
    StatusCode, Url,
    dns::{Addrs, Name, Resolve, Resolving},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::Sha256;
use subtle::ConstantTimeEq;
use zeroize::Zeroize;

use super::super::RpcError;
use crate::{auth::random_secret, gateway::HttpClientFactory};

const MAX_BODY: usize = 256 * 1024;
const MAX_CHALLENGE_RESPONSE: usize = 4096;
const TIMEOUT: Duration = Duration::from_secs(10);
const ROTATION_MS: i64 = 5 * 60_000;

#[derive(Serialize, Deserialize)]
struct Key(Vec<u8>);

impl Drop for Key {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Keys {
    current: Key,
    previous: Option<(Key, i64)>,
}

impl Keys {
    pub fn parse(secret: &str) -> Result<Self, RpcError> {
        let invalid = || RpcError::new(-32602, "Invalid webhook secret");
        let encoded = secret
            .strip_prefix("whsec_")
            .filter(|s| s.len() <= 88)
            .ok_or_else(invalid)?;
        let current = Key(STANDARD.decode(encoded).map_err(|_| invalid())?);
        if !(24..=64).contains(&current.0.len()) {
            return Err(invalid());
        }
        Ok(Self {
            current,
            previous: None,
        })
    }

    pub fn rotate(&mut self, old: Self, now: i64) {
        self.previous = if bool::from(self.current.0.ct_eq(&old.current.0)) {
            old.previous.filter(|(_, until)| *until > now)
        } else {
            Some((old.current, now + ROTATION_MS))
        };
    }

    fn sign(&self, id: &str, now: i64, body: &[u8]) -> String {
        let sign = |key: &Key| {
            let mut mac = Hmac::<Sha256>::new_from_slice(&key.0).expect("HMAC accepts any key");
            mac.update(format!("{id}.{}.", now / 1000).as_bytes());
            mac.update(body);
            format!("v1,{}", STANDARD.encode(mac.finalize().into_bytes()))
        };
        let mut signature = sign(&self.current);
        if let Some((key, until)) = &self.previous
            && now < *until
        {
            signature.push(' ');
            signature.push_str(&sign(key));
        }
        signature
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Failure {
    Unsafe,
    Unreachable,
    Timeout,
    Challenge,
    TooLarge,
}

impl Failure {
    pub fn rpc(self) -> RpcError {
        let reason = match self {
            Self::Unsafe => "invalid_url",
            Self::Unreachable => "connection_failed",
            Self::Timeout => "timeout",
            Self::Challenge | Self::TooLarge => "challenge_failed",
        };
        RpcError::with_data(-32015, "CallbackEndpointError", json!({"reason":reason}))
    }
}

fn public(ip: IpAddr) -> bool {
    // Limit IPv6 to public unicast. Also refuse transition mechanisms and special assignment
    // space, even when an embedded IPv4 address would itself be routable.
    tartan_atproto::fetch::is_public(ip)
        && match ip {
            IpAddr::V4(_) => true,
            IpAddr::V6(v6) => {
                let [a, b, ..] = v6.segments();
                (0x2000..0x4000).contains(&a) && a != 0x2002 && !(a == 0x2001 && b < 0x200)
            }
        }
}

pub(super) fn endpoint(raw: &str) -> Result<Url, Failure> {
    if raw.len() > 2048 || raw.contains(['\\', '\r', '\n', '\t']) || raw.trim() != raw {
        return Err(Failure::Unsafe);
    }
    let url = Url::parse(raw).map_err(|_| Failure::Unsafe)?;
    let host = url.host_str().ok_or(Failure::Unsafe)?;
    if url.scheme() != "https"
        || url.fragment().is_some()
        || url.port() == Some(0)
        || !url.username().is_empty()
        || url.password().is_some()
        || raw.split_once("://").is_none_or(|(_, rest)| {
            rest.split(['/', '?', '#'])
                .next()
                .is_none_or(|a| a.is_empty() || a.contains('@'))
        })
    {
        return Err(Failure::Unsafe);
    }
    let name = host.trim_end_matches('.');
    if name == "localhost"
        || name.ends_with(".localhost")
        || name.ends_with(".local")
        || name.ends_with(".internal")
    {
        return Err(Failure::Unsafe);
    }
    // Hyper bypasses the DNS resolver for IP literals. Url has already normalized alternative
    // IPv4 spellings. An IPv6 literal is enclosed in square brackets.
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>()
        && !public(ip)
    {
        return Err(Failure::Unsafe);
    }
    Ok(url)
}

/// There is no fallback DNS lookup. Hyper gets exactly the addresses checked here and uses the
/// original URL host for SNI and certificate verification.
struct Pinned(Vec<SocketAddr>);

impl Pinned {
    fn new(addresses: Vec<SocketAddr>) -> Result<Self, Failure> {
        if addresses.is_empty() {
            return Err(Failure::Unreachable);
        }
        if !addresses.iter().all(|addr| public(addr.ip())) {
            return Err(Failure::Unsafe);
        }
        Ok(Self(addresses))
    }

    async fn resolve(url: &Url) -> Result<Self, Failure> {
        let host = url
            .host_str()
            .ok_or(Failure::Unsafe)?
            .trim_matches(['[', ']']);
        let addresses = tokio::net::lookup_host((host, url.port().unwrap_or(443)))
            .await
            .map_err(|_| Failure::Unreachable)?;
        Self::new(addresses.collect())
    }

    fn client(self) -> reqwest::ClientBuilder {
        reqwest::Client::builder()
            .no_proxy()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .dns_resolver(Arc::new(self))
            .connect_timeout(Duration::from_secs(5))
            .timeout(TIMEOUT)
    }
}

impl Resolve for Pinned {
    fn resolve(&self, _: Name) -> Resolving {
        let addresses = self.0.clone();
        Box::pin(async move { Ok(Box::new(addresses.into_iter()) as Addrs) })
    }
}

pub(super) struct Request<'a> {
    pub url: &'a Url,
    pub subscription: &'a str,
    pub id: &'a str,
    pub now: i64,
    pub keys: &'a Keys,
    pub body: Vec<u8>,
    pub verification: bool,
}

impl Request<'_> {
    pub(super) fn signed(self, client: &reqwest::Client) -> reqwest::RequestBuilder {
        client
            .post(self.url.clone())
            .header("Content-Type", "application/json")
            .header("webhook-id", self.id)
            .header("webhook-timestamp", self.now / 1000)
            .header(
                "webhook-signature",
                self.keys.sign(self.id, self.now, &self.body),
            )
            .header("X-MCP-Subscription-Id", self.subscription)
            .body(self.body)
    }
}

#[async_trait]
pub(super) trait Transport: Send + Sync {
    async fn post(&self, request: Request<'_>) -> Result<(StatusCode, Vec<u8>), Failure>;
}

pub(super) struct Https;

async fn read_response(
    response: reqwest::Response,
    verification: bool,
) -> Result<(StatusCode, Vec<u8>), Failure> {
    let status = response.status();
    if status.is_redirection() {
        return Err(Failure::Unsafe);
    }
    let echo = if verification && status.is_success() {
        HttpClientFactory::read_capped_bytes(response, MAX_CHALLENGE_RESPONSE)
            .await
            .map_err(|_| Failure::Challenge)?
    } else {
        Vec::new()
    };
    Ok((status, echo))
}

#[async_trait]
impl Transport for Https {
    async fn post(&self, request: Request<'_>) -> Result<(StatusCode, Vec<u8>), Failure> {
        if request.body.len() > MAX_BODY {
            return Err(Failure::TooLarge);
        }
        tokio::time::timeout(TIMEOUT, async {
            let client = Pinned::resolve(request.url)
                .await?
                .client()
                .build()
                .map_err(|_| Failure::Unreachable)?;
            let verification = request.verification;
            let response = request.signed(&client).send().await.map_err(|error| {
                if error.is_timeout() {
                    Failure::Timeout
                } else {
                    Failure::Unreachable
                }
            })?;
            read_response(response, verification).await
        })
        .await
        .map_err(|_| Failure::Timeout)?
    }
}

pub(super) async fn verify(
    transport: &dyn Transport,
    url: &Url,
    subscription: &str,
    keys: &Keys,
    now: i64,
) -> Result<(), Failure> {
    let challenge = random_secret().ok_or(Failure::Unreachable)?;
    let id = format!("msg_{}", random_secret().ok_or(Failure::Unreachable)?);
    let body = serde_json::to_vec(&json!({"type":"verification", "challenge":challenge}))
        .map_err(|_| Failure::Challenge)?;
    let (status, echo) = transport
        .post(Request {
            url,
            subscription,
            id: &id,
            now,
            keys,
            body,
            verification: true,
        })
        .await?;
    #[derive(Deserialize)]
    struct Echo {
        challenge: String,
    }
    let echo: Echo = serde_json::from_slice(&echo).map_err(|_| Failure::Challenge)?;
    if !status.is_success() || !bool::from(challenge.as_bytes().ct_eq(echo.challenge.as_bytes())) {
        return Err(Failure::Challenge);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_the_normalized_destination_and_every_resolved_address() {
        for url in [
            "http://example.org/",
            "https://user@example.org/",
            "https://@example.org/",
            "https://example.org#fragment",
            "https://example.org:0/",
            "https://localhost./",
            "https://host.internal",
            "https://test.local",
            "https://127.1",
            "https://2130706433",
            "https://0xa9fea9fe",
            "https://192.168.2.1",
            "https://[::1]",
            "https://[fc00::1]",
            "https://[::ffff:127.0.0.1]",
            "https://[64:ff9b::7f00:1]",
            "https://[2002:7f00:1::]",
            "https://[2001:db8::1]",
            "https://[ff02::1]",
            "https://100.64.0.1",
        ] {
            assert_eq!(endpoint(url), Err(Failure::Unsafe), "{url}");
        }
        let url = endpoint("https://Example.org:443/cb?token=x").expect("https");
        assert_eq!(url.as_str(), "https://example.org/cb?token=x");
        let public = "1.1.1.1:443".parse().expect("address");
        let private = "10.0.0.1:443".parse().expect("address");
        let public6 = "[2606:4700:4700::1111]:443".parse().expect("address");
        assert!(Pinned::new(vec![public, public6]).is_ok());
        assert!(matches!(
            Pinned::new(vec![public, private]),
            Err(Failure::Unsafe)
        ));
        assert!(matches!(Pinned::new(vec![]), Err(Failure::Unreachable)));
    }

    fn secret(byte: u8, len: usize) -> String {
        format!("whsec_{}", STANDARD.encode(vec![byte; len]))
    }

    #[tokio::test]
    async fn refuses_redirects_and_oversized_requests_or_challenges() {
        let response = |code: u16| {
            http::Response::builder()
                .status(code)
                .body(vec![0; MAX_CHALLENGE_RESPONSE + 1])
                .expect("response")
                .into()
        };
        for verification in [true, false] {
            assert_eq!(
                read_response(response(307), verification).await,
                Err(Failure::Unsafe)
            );
        }
        assert_eq!(
            read_response(response(200), true).await,
            Err(Failure::Challenge)
        );
        // The recipient's response body is irrelevant outside verification.
        assert_eq!(
            read_response(response(200), false).await,
            Ok((StatusCode::OK, vec![]))
        );
        let url = endpoint("https://receiver.example/events").expect("URL");
        let keys = Keys::parse(&secret(1, 32)).expect("key");
        let result = Https
            .post(Request {
                url: &url,
                keys: &keys,
                subscription: "sub",
                id: "event",
                now: 0,
                body: vec![0; MAX_BODY + 1],
                verification: false,
            })
            .await;
        assert_eq!(result, Err(Failure::TooLarge));
    }

    #[test]
    fn standard_webhooks_signs_the_original_bytes_and_rotates_for_a_bounded_window() {
        for invalid in [
            String::new(),
            STANDARD.encode([0; 32]),
            "whsec_!".to_owned(),
            secret(7, 23),
            secret(7, 65),
        ] {
            assert!(Keys::parse(&invalid).is_err());
        }
        for len in [24, 64] {
            assert!(Keys::parse(&secret(1, len)).is_ok());
        }
        let now = 1_700_000_000_999;
        let body = br#"{"type":"verification","challenge":"test"}"#;
        let id = "msg_example";
        let old = Keys::parse(&secret(7, 32)).expect("old key");
        let first = "v1,0lsZO0VO85jpTfhRz/0+fms9sb1TStotV/DSwewq314=";
        assert_eq!(old.sign(id, now, body), first);
        let mut keys = Keys::parse(&secret(8, 32)).expect("new key");
        keys.rotate(old, now);
        let both = format!("v1,lXwl7mRcAeblm0zsNAhgJtsMWikODFvy3P6/xt2LicU= {first}");
        assert_eq!(keys.sign(id, now, body), both);
        let mut refreshed = Keys::parse(&secret(8, 32)).expect("same key");
        refreshed.rotate(keys, now);
        assert_eq!(refreshed.sign(id, now, body), both);
        assert!(!refreshed.sign(id, now + ROTATION_MS, body).contains(' '));
    }

    struct Receiver(StatusCode, bool);

    #[async_trait]
    impl Transport for Receiver {
        async fn post(&self, request: Request<'_>) -> Result<(StatusCode, Vec<u8>), Failure> {
            assert!(request.verification);
            let request = request
                .signed(&reqwest::Client::new())
                .build()
                .expect("POST");
            assert_eq!(request.method(), reqwest::Method::POST);
            assert_eq!(request.headers()["x-mcp-subscription-id"], "sub_1");
            assert_eq!(request.headers()["webhook-timestamp"], "1700000000");
            let body = request
                .body()
                .and_then(reqwest::Body::as_bytes)
                .expect("body");
            let json: serde_json::Value = serde_json::from_slice(body).expect("JSON");
            assert_eq!(json["type"], "verification");
            assert!(json["challenge"].as_str().expect("challenge").len() >= 32);
            let echo = if self.1 {
                json["challenge"].clone()
            } else {
                json!("wrong")
            };
            Ok((self.0, json!({"challenge":echo}).to_string().into_bytes()))
        }
    }

    #[tokio::test]
    async fn challenge_requires_a_successful_echo() {
        let url = endpoint("https://receiver.example").expect("URL");
        let keys = Keys::parse(&secret(7, 32)).expect("key");
        for (status, echo, expected) in [
            (StatusCode::OK, true, Ok(())),
            (StatusCode::OK, false, Err(Failure::Challenge)),
            (
                StatusCode::TEMPORARY_REDIRECT,
                true,
                Err(Failure::Challenge),
            ),
            (StatusCode::BAD_GATEWAY, true, Err(Failure::Challenge)),
        ] {
            let result = verify(
                &Receiver(status, echo),
                &url,
                "sub_1",
                &keys,
                1_700_000_000_000,
            )
            .await;
            assert_eq!(result, expected);
        }
    }
}
