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
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::identity::DidResolver;
use crate::xrpc::Session;

const SIGNATURE_PARAMS: &str =
    r#"("authorization" "atproto-space-audience");tag="atproto-space-credential""#;
/// Renew credentials this long before they expire.
const RENEW_MARGIN: Duration = Duration::from_mins(1);

#[derive(Clone, Zeroize, ZeroizeOnDrop)]
struct Cached {
    credential: String,
    expires_at: u64,
}

/// Obtains, caches and presents space credentials.
pub struct SpaceCredentials {
    key: SigningKey,
    cache: Mutex<HashMap<String, Cached>>,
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

    /// Evicts any cached credential for `vault` (for example after HTTP 401).
    pub async fn invalidate(&self, vault: &VaultRef) {
        self.invalidate_space(vault.as_str()).await;
    }

    /// Evicts any cached credential for the space `space` (`at:space/...`).
    pub async fn invalidate_space(&self, space: &str) {
        self.cache.lock().await.remove(space);
    }

    /// Returns a valid credential for `vault`, obtaining one if needed without
    /// holding the cache lock across network calls.
    pub async fn credential(
        &self,
        session: &Session,
        resolver: &dyn DidResolver,
        vault: &VaultRef,
    ) -> Result<String> {
        self.space_credential(session, resolver, vault.as_str(), vault.authority())
            .await
    }

    /// Returns a valid credential for any space (`at:space/...`) hosted by
    /// `authority`, such as an introduction mailbox, obtaining one if needed.
    pub async fn space_credential(
        &self,
        session: &Session,
        resolver: &dyn DidResolver,
        space: &str,
        authority: &str,
    ) -> Result<String> {
        let cutoff = now().saturating_add(RENEW_MARGIN.as_secs());
        {
            let mut cache = self.cache.lock().await;
            cache.retain(|_, c| c.expires_at > cutoff);
            if let Some(c) = cache.get(space) {
                return Ok(c.credential.clone());
            }
        }

        let delegation = session
            .query("com.atproto.space.getDelegationToken", &[("space", space)])
            .await?;
        let token = Zeroizing::new(
            delegation["token"]
                .as_str()
                .ok_or_else(|| Error::malformed("getDelegationToken", "missing token"))?
                .to_owned(),
        );
        let host = resolver.pds_endpoint(authority).await?;
        let res = session
            .xrpc()
            .procedure(
                &host,
                "com.atproto.space.authorizeSpaceSync",
                &serde_json::json!({
                    "space": space,
                    "credentialKey": self.key_id(),
                    "delegationToken": token.as_str(),
                }),
                HeaderMap::new(),
            )
            .await?;
        let credential = res["credential"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::malformed("authorizeSpaceSync", "missing credential"))?
            .to_owned();
        let expires_at = jwt_exp(&credential);

        let insert_cutoff = now().saturating_add(RENEW_MARGIN.as_secs());
        let mut cache = self.cache.lock().await;
        cache.retain(|_, c| c.expires_at > insert_cutoff);
        if expires_at > insert_cutoff {
            cache.insert(
                space.to_owned(),
                Cached {
                    credential: credential.clone(),
                    expires_at,
                },
            );
        }
        Ok(credential)
    }

    /// Headers for a request authorized by `credential`, addressed to the
    /// account `audience`: the repo owner for repo reads, the space
    /// authority for writer listings.
    pub fn headers(&self, credential: &str, audience: &str) -> Result<HeaderMap> {
        let authorization = format!("Atproto-Space-Credential {credential}");
        let base = format!(
            "\"authorization\": {authorization}\n\"atproto-space-audience\": {audience}\n\"@signature-params\": {SIGNATURE_PARAMS}"
        );
        let sig: Signature = self.key.sign(base.as_bytes());
        let mut h = HeaderMap::new();
        let mut put = |k: &'static str, v: String| -> Result<()> {
            let val = HeaderValue::from_str(&v)
                .map_err(|e| Error::malformed("space credential header", e))?;
            h.insert(k, val);
            Ok(())
        };
        put("authorization", authorization)?;
        put("atproto-space-audience", audience.to_owned())?;
        put("signature-input", format!("sig={SIGNATURE_PARAMS}"))?;
        put(
            "signature",
            format!("sig=:{}:", STANDARD.encode(sig.to_bytes())),
        )?;
        Ok(h)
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

    #[test]
    fn headers_reject_crlf_injection_instead_of_panicking() {
        let creds = SpaceCredentials::new();
        assert!(
            creds
                .headers("tok\r\nEvil: 1", "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa")
                .is_err()
        );
        assert!(creds.headers("tok", "did:plc:a\nEvil: 1").is_err());
        let ok = creds
            .headers("tok", "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa")
            .unwrap();
        assert!(ok.contains_key("signature"));
    }

    #[tokio::test]
    async fn cache_evicts_expired_and_invalidates() {
        let creds = SpaceCredentials::new();
        let vault = VaultRef::parse(
            "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/team",
        )
        .unwrap();
        {
            let mut cache = creds.cache.lock().await;
            cache.insert(
                vault.as_str().to_owned(),
                Cached {
                    credential: "expired".into(),
                    expires_at: 1,
                },
            );
        }
        creds.invalidate(&vault).await;
        assert!(!creds.cache.lock().await.contains_key(vault.as_str()));
    }
}
