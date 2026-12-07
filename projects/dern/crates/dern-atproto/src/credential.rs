//! Space credentials: how a member reads other members' repos in a space.
//!
//! 1. The member's PDS issues a short-lived delegation token for the space.
//! 2. The space host (the authority's PDS) exchanges it for a space
//!    credential bound to a P-256 key held here.
//! 3. Each read carries the credential plus an RFC 9421 signature over it and
//!    the audience DID, made with that key.

use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use dern_core::vault::VaultRef;
use dern_core::{Error, Result};
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::Generate as _;
use reqwest::header::{HeaderMap, HeaderValue};
use tokio::sync::Mutex;

use crate::identity::DidResolver;
use crate::xrpc::Session;

const SIGNATURE_PARAMS: &str =
    r#"("authorization" "atproto-space-audience");tag="atproto-space-credential""#;
/// Renew credentials this long before they expire.
const RENEW_MARGIN: Duration = Duration::from_mins(1);

#[derive(Clone)]
struct Cached {
    credential: String,
    expires_at: u64,
}

/// Obtains, caches and presents space credentials.
pub struct SpaceCredentials {
    key: SigningKey,
    cache: Mutex<HashMap<VaultRef, Cached>>,
}

impl Default for SpaceCredentials {
    fn default() -> Self {
        Self::new()
    }
}

/// Encodes a P-256 public key as a `did:key`.
fn did_key(key: &SigningKey) -> String {
    let point = key.verifying_key().to_sec1_point(true);
    let mut bytes = vec![0x80, 0x24]; // multicodec p256-pub, varint encoded
    bytes.extend_from_slice(point.as_bytes());
    format!("did:key:z{}", bs58::encode(bytes).into_string())
}

fn jwt_exp(token: &str) -> u64 {
    token
        .split('.')
        .nth(1)
        .and_then(|p| URL_SAFE_NO_PAD.decode(p).ok())
        .and_then(|p| serde_json::from_slice::<serde_json::Value>(&p).ok())
        .and_then(|v| v["exp"].as_u64())
        .unwrap_or(0)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl SpaceCredentials {
    /// Generates a fresh, in-memory credential key.
    #[must_use]
    pub fn new() -> Self {
        Self {
            key: SigningKey::generate(),
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// The `did:key` credentials are bound to.
    #[must_use]
    pub fn key_id(&self) -> String {
        did_key(&self.key)
    }

    /// Returns a valid credential for `vault`, obtaining one if needed.
    pub async fn credential(
        &self,
        session: &Session,
        resolver: &dyn DidResolver,
        vault: &VaultRef,
    ) -> Result<String> {
        let mut cache = self.cache.lock().await;
        if let Some(c) = cache.get(vault)
            && c.expires_at > now() + RENEW_MARGIN.as_secs()
        {
            return Ok(c.credential.clone());
        }
        let delegation = session
            .query(
                "com.atproto.space.getDelegationToken",
                &[("space", vault.as_str())],
            )
            .await?;
        let token = delegation["token"]
            .as_str()
            .ok_or_else(|| Error::malformed("getDelegationToken", "missing token"))?;
        let host = resolver.pds_endpoint(vault.authority()).await?;
        let res = session
            .xrpc()
            .procedure(
                &host,
                "com.atproto.space.authorizeSpaceSync",
                &serde_json::json!({
                    "space": vault.as_str(),
                    "credentialKey": self.key_id(),
                    "delegationToken": token,
                }),
                HeaderMap::new(),
            )
            .await?;
        let credential = res["credential"]
            .as_str()
            .ok_or_else(|| Error::malformed("authorizeSpaceSync", "missing credential"))?
            .to_owned();
        let cached = Cached {
            expires_at: jwt_exp(&credential),
            credential: credential.clone(),
        };
        cache.insert(vault.clone(), cached);
        Ok(credential)
    }

    /// Headers for a request authorized by `credential`, addressed to the
    /// account `audience`: the repo owner for repo reads, the space
    /// authority for writer listings.
    #[must_use]
    pub fn headers(&self, credential: &str, audience: &str) -> HeaderMap {
        let authorization = format!("Atproto-Space-Credential {credential}");
        let base = format!(
            "\"authorization\": {authorization}\n\"atproto-space-audience\": {audience}\n\"@signature-params\": {SIGNATURE_PARAMS}"
        );
        let sig: Signature = self.key.sign(base.as_bytes());
        let mut h = HeaderMap::new();
        let mut put = |k: &'static str, v: String| {
            h.insert(k, HeaderValue::from_str(&v).expect("ascii header"));
        };
        put("authorization", authorization);
        put("atproto-space-audience", audience.to_owned());
        put("signature-input", format!("sig={SIGNATURE_PARAMS}"));
        put(
            "signature",
            format!("sig=:{}:", STANDARD.encode(sig.to_bytes())),
        );
        h
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn did_key_uses_the_p256_multicodec() {
        let id = SpaceCredentials::new().key_id();
        assert!(id.starts_with("did:key:zDn"), "{id}");
    }

    #[test]
    fn reads_jwt_expiry() {
        let payload = URL_SAFE_NO_PAD.encode(br#"{"exp":1234}"#);
        assert_eq!(jwt_exp(&format!("h.{payload}.s")), 1234);
    }
}
