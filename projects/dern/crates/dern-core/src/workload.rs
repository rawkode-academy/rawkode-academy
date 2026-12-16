//! Sans-IO OIDC workload identity federation and Kubernetes External Secrets helpers.
//!
//! Verifies OIDC ID/workload JWTs (`RS256` via `ring` and `ES256` via `p256`)
//! against caller-pinned [`JwkSet`]s without performing network IO or accepting
//! `alg=none` or unverified fallbacks. Verified claims are matched against
//! [`WorkloadPolicy`] rules to issue scoped ephemeral machine bundles and
//! render Kubernetes `SecretStore` / `ExternalSecret` manifests and webhook
//! secret-provider payloads.

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use p256::ecdsa::signature::Verifier as _;
use p256::ecdsa::{Signature as P256Signature, VerifyingKey as P256VerifyingKey};
use ring::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
use serde::{Deserialize, Deserializer, Serialize};
use url::{Host, Url};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::bundle::{self, Bundle, MachinePublic, SealBundle, TrustAnchor};
use crate::encoding::b64;
use crate::env_policy;
use crate::keys::{DeviceId, DeviceKeys, LocalIdentity};
use crate::records::{DeviceRecord, RootRecord};
use crate::vault::VaultRef;
use crate::{Error, Result};

/// Maximum accepted OIDC JWT byte length (64 KiB).
pub const MAX_JWT_BYTES: usize = 64 * 1024;
/// Default allowed clock skew in seconds (`60`).
pub const DEFAULT_CLOCK_SKEW_SECS: u64 = 60;
/// Maximum allowed clock skew in seconds (`300`).
pub const MAX_CLOCK_SKEW_SECS: u64 = 300;
/// Protocol schema identifier for JSON webhook secret-provider responses.
pub const SECRET_PROVIDER_SCHEMA: &str = "academy.rawkode.dern.workload.v1";

/// Supported asymmetric JWS algorithms for OIDC JWT verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OidcAlgorithm {
    /// RSASSA-PKCS1-v1_5 using SHA-256.
    #[serde(rename = "RS256")]
    Rs256,
    /// ECDSA using P-256 and SHA-256.
    #[serde(rename = "ES256")]
    Es256,
}

impl OidcAlgorithm {
    /// Canonical JWA name (`"RS256"` or `"ES256"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rs256 => "RS256",
            Self::Es256 => "ES256",
        }
    }

    /// Parses a supported JWA algorithm name, rejecting `none` and all others.
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "RS256" => Ok(Self::Rs256),
            "ES256" => Ok(Self::Es256),
            other => Err(Error::NotAuthorized(format!(
                "unsupported or disallowed OIDC JWT algorithm {other:?}"
            ))),
        }
    }
}

impl fmt::Display for OidcAlgorithm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A single public JSON Web Key (`RSA` or `EC` `P-256`) inside a pinned [`JwkSet`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Jwk {
    /// Key type (`"RSA"` or `"EC"`).
    pub kty: String,
    /// Optional key identifier matching JWT `kid` header.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kid: Option<String>,
    /// Optional public key use (`"sig"`).
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "use")]
    pub key_use: Option<String>,
    /// Optional JWA algorithm pin (`"RS256"` or `"ES256"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alg: Option<String>,
    /// RSA modulus (`n`), unpadded base64url big-endian unsigned integer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n: Option<String>,
    /// RSA exponent (`e`), unpadded base64url big-endian unsigned integer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub e: Option<String>,
    /// Elliptic curve (`"P-256"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crv: Option<String>,
    /// EC X coordinate (32-byte unpadded base64url big-endian).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<String>,
    /// EC Y coordinate (32-byte unpadded base64url big-endian).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<String>,
}

impl Jwk {
    /// Builds an `RSA` (`RS256`) public JWK from raw modulus `n` and exponent `e` bytes.
    #[must_use]
    pub fn rsa(kid: Option<String>, n: &[u8], e: &[u8]) -> Self {
        Self {
            kty: "RSA".into(),
            kid,
            key_use: Some("sig".into()),
            alg: Some("RS256".into()),
            n: Some(b64(n)),
            e: Some(b64(e)),
            crv: None,
            x: None,
            y: None,
        }
    }

    /// Builds an `EC` `P-256` (`ES256`) public JWK from raw 32-byte `(x, y)` coordinates.
    #[must_use]
    pub fn ec_p256(kid: Option<String>, x: &[u8; 32], y: &[u8; 32]) -> Self {
        Self {
            kty: "EC".into(),
            kid,
            key_use: Some("sig".into()),
            alg: Some("ES256".into()),
            n: None,
            e: None,
            crv: Some("P-256".into()),
            x: Some(b64(x)),
            y: Some(b64(y)),
        }
    }

    /// Builds an `EC` `P-256` (`ES256`) JWK from a `p256` verifying key.
    pub fn from_p256_verifying_key(kid: Option<String>, vk: &P256VerifyingKey) -> Result<Self> {
        let point = vk.to_sec1_point(false);
        let bytes = point.as_bytes();
        if bytes.len() != 65 || bytes[0] != 0x04 {
            return Err(Error::malformed(
                "P-256 key",
                "expected uncompressed SEC1 point",
            ));
        }
        let x: [u8; 32] = bytes[1..33].try_into().expect("32 bytes");
        let y: [u8; 32] = bytes[33..65].try_into().expect("32 bytes");
        Ok(Self::ec_p256(kid, &x, &y))
    }
}

/// Caller-pinned JSON Web Key Set for offline/sans-IO OIDC verification.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct JwkSet {
    /// Public keys in the set.
    pub keys: Vec<Jwk>,
}

impl JwkSet {
    /// Parses a JSON-encoded JWKS document.
    pub fn from_json(raw: &str) -> Result<Self> {
        serde_json::from_str(raw).map_err(|e| Error::malformed("jwks", e))
    }
}

#[derive(Deserialize)]
struct JwtHeader {
    alg: String,
    #[serde(default)]
    kid: Option<String>,
    #[serde(default)]
    crit: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum AudienceWire {
    One(String),
    Many(Vec<String>),
}

fn deserialize_aud<'de, D>(deserializer: D) -> std::result::Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    match AudienceWire::deserialize(deserializer)? {
        AudienceWire::One(s) => Ok(vec![s]),
        AudienceWire::Many(xs) => Ok(xs),
    }
}

/// Verified claims extracted from an OIDC JWT.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OidcClaims {
    /// Token issuer (`iss`).
    pub iss: String,
    /// Subject identifier (`sub`).
    pub sub: String,
    /// Audience list (`aud`).
    #[serde(deserialize_with = "deserialize_aud")]
    pub aud: Vec<String>,
    /// Expiration timestamp in Unix seconds (`exp`).
    pub exp: u64,
    /// Optional not-before timestamp in Unix seconds (`nbf`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nbf: Option<u64>,
    /// Optional issued-at timestamp in Unix seconds (`iat`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iat: Option<u64>,
    /// Optional JWT identifier (`jti`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jti: Option<String>,
    /// Additional provider-specific claims preserved from the token payload.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// Verification rules enforced by [`verify_oidc_jwt`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OidcVerificationOptions {
    /// Required exact issuer (`iss`).
    pub expected_issuer: String,
    /// Required audience (`aud` must contain this value).
    pub expected_audience: String,
    /// Optional glob pattern that `sub` must match.
    pub expected_subject_pattern: Option<String>,
    /// Clock skew allowance in seconds (clamped/validated up to [`MAX_CLOCK_SKEW_SECS`]).
    pub clock_skew_secs: u64,
    /// Require the `nbf` claim to be present (`nbf` is always enforced when present).
    pub require_nbf: bool,
    /// Current wall-clock time in Unix seconds.
    pub now: u64,
}

impl OidcVerificationOptions {
    /// Builds verification options with [`DEFAULT_CLOCK_SKEW_SECS`] (60s).
    #[must_use]
    pub fn new(
        expected_issuer: impl Into<String>,
        expected_audience: impl Into<String>,
        now: u64,
    ) -> Self {
        Self {
            expected_issuer: expected_issuer.into(),
            expected_audience: expected_audience.into(),
            expected_subject_pattern: None,
            clock_skew_secs: DEFAULT_CLOCK_SKEW_SECS,
            require_nbf: false,
            now,
        }
    }
}

fn decode_jwt_b64url(what: &'static str, segment: &str) -> Result<Vec<u8>> {
    if segment.is_empty() || segment.contains('=') || segment.chars().any(char::is_whitespace) {
        return Err(Error::malformed(what, "invalid base64url JWT segment"));
    }
    URL_SAFE_NO_PAD
        .decode(segment)
        .map_err(|e| Error::malformed(what, e))
}

fn verify_rs256(jwk: &Jwk, signing_input: &[u8], signature: &[u8]) -> Result<()> {
    let n_b64 = jwk
        .n
        .as_deref()
        .ok_or_else(|| Error::malformed("RSA JWK", "missing modulus n"))?;
    let e_b64 = jwk
        .e
        .as_deref()
        .ok_or_else(|| Error::malformed("RSA JWK", "missing exponent e"))?;
    let n = decode_jwt_b64url("RSA JWK modulus", n_b64)?;
    let e = decode_jwt_b64url("RSA JWK exponent", e_b64)?;
    if n.len() < 256 {
        return Err(Error::NotAuthorized(
            "RSA key modulus must be at least 2048 bits".into(),
        ));
    }
    RsaPublicKeyComponents { n: &n, e: &e }
        .verify(&RSA_PKCS1_2048_8192_SHA256, signing_input, signature)
        .map_err(|_| Error::BadSignature("OIDC RS256 JWT"))
}

fn verify_es256(jwk: &Jwk, signing_input: &[u8], signature: &[u8]) -> Result<()> {
    if jwk.crv.as_deref() != Some("P-256") {
        return Err(Error::malformed("EC JWK", "expected curve P-256"));
    }
    let x_b64 = jwk
        .x
        .as_deref()
        .ok_or_else(|| Error::malformed("EC JWK", "missing coordinate x"))?;
    let y_b64 = jwk
        .y
        .as_deref()
        .ok_or_else(|| Error::malformed("EC JWK", "missing coordinate y"))?;
    let x = decode_jwt_b64url("EC JWK x", x_b64)?;
    let y = decode_jwt_b64url("EC JWK y", y_b64)?;
    if x.len() != 32 || y.len() != 32 {
        return Err(Error::malformed(
            "EC JWK",
            "P-256 coordinates must be 32 bytes each",
        ));
    }
    let mut sec1 = [0u8; 65];
    sec1[0] = 0x04;
    sec1[1..33].copy_from_slice(&x);
    sec1[33..65].copy_from_slice(&y);
    let vk = P256VerifyingKey::from_sec1_bytes(&sec1)
        .map_err(|_| Error::malformed("EC JWK", "invalid P-256 public key point"))?;
    if signature.len() != 64 {
        return Err(Error::BadSignature("OIDC ES256 JWT"));
    }
    let sig =
        P256Signature::from_slice(signature).map_err(|_| Error::BadSignature("OIDC ES256 JWT"))?;
    vk.verify(signing_input, &sig)
        .map_err(|_| Error::BadSignature("OIDC ES256 JWT"))
}

fn jwk_matches_header(jwk: &Jwk, alg: OidcAlgorithm, header_kid: Option<&str>) -> bool {
    if let Some(use_str) = &jwk.key_use
        && use_str != "sig"
    {
        return false;
    }
    if let Some(jwk_alg) = &jwk.alg
        && jwk_alg != alg.as_str()
    {
        return false;
    }
    if let Some(kid) = header_kid
        && jwk.kid.as_deref() != Some(kid)
    {
        return false;
    }
    match alg {
        OidcAlgorithm::Rs256 => jwk.kty == "RSA",
        OidcAlgorithm::Es256 => jwk.kty == "EC",
    }
}

fn validate_oidc_claims(claims: &OidcClaims, opts: &OidcVerificationOptions) -> Result<()> {
    if claims.iss != opts.expected_issuer {
        return Err(Error::NotAuthorized(format!(
            "OIDC issuer {:?} does not match expected {:?}",
            claims.iss, opts.expected_issuer
        )));
    }
    if claims.aud.is_empty() || !claims.aud.iter().any(|a| a == &opts.expected_audience) {
        return Err(Error::NotAuthorized(format!(
            "OIDC audience {:?} does not include expected {:?}",
            claims.aud, opts.expected_audience
        )));
    }
    if claims.sub.trim().is_empty() {
        return Err(Error::NotAuthorized("OIDC JWT sub claim is empty".into()));
    }
    if let Some(pattern) = &opts.expected_subject_pattern
        && !matches_subject_pattern(pattern, &claims.sub)
    {
        return Err(Error::NotAuthorized(format!(
            "OIDC subject {:?} does not match pattern {:?}",
            claims.sub, pattern
        )));
    }
    let skew = opts.clock_skew_secs;
    if opts.now >= claims.exp.saturating_add(skew) {
        return Err(Error::NotAuthorized("OIDC JWT has expired".into()));
    }
    match claims.nbf {
        Some(nbf) if opts.now.saturating_add(skew) < nbf => {
            return Err(Error::NotAuthorized(
                "OIDC JWT is not yet valid (nbf)".into(),
            ));
        }
        None if opts.require_nbf => {
            return Err(Error::NotAuthorized(
                "OIDC JWT is missing required nbf claim".into(),
            ));
        }
        _ => {}
    }
    Ok(())
}

/// Verifies an OIDC JWT (`RS256` or `ES256`) against a pinned [`JwkSet`] and
/// strict claims rules (`iss`, `aud`, `sub`, `exp`, `nbf`, optional `sub`
/// pattern) without network IO or unverified fallbacks.
pub fn verify_oidc_jwt(
    token: &str,
    jwks: &JwkSet,
    opts: &OidcVerificationOptions,
) -> Result<OidcClaims> {
    if token.is_empty() || token.len() > MAX_JWT_BYTES || token.chars().any(char::is_whitespace) {
        return Err(Error::malformed(
            "OIDC JWT",
            "empty, oversized, or whitespace",
        ));
    }
    if opts.expected_issuer.trim().is_empty() || opts.expected_audience.trim().is_empty() {
        return Err(Error::malformed(
            "OIDC options",
            "expected_issuer and expected_audience must not be empty",
        ));
    }
    if opts.clock_skew_secs > MAX_CLOCK_SKEW_SECS {
        return Err(Error::Protocol(format!(
            "clock_skew_secs {} exceeds maximum {MAX_CLOCK_SKEW_SECS}",
            opts.clock_skew_secs
        )));
    }

    let mut parts = token.split('.');
    let header_b64 = parts
        .next()
        .ok_or_else(|| Error::malformed("OIDC JWT", "missing header"))?;
    let payload_b64 = parts
        .next()
        .ok_or_else(|| Error::malformed("OIDC JWT", "missing payload"))?;
    let sig_b64 = parts
        .next()
        .ok_or_else(|| Error::malformed("OIDC JWT", "missing signature"))?;
    if parts.next().is_some() {
        return Err(Error::malformed("OIDC JWT", "expected exactly 3 segments"));
    }

    let header_bytes = decode_jwt_b64url("OIDC JWT header", header_b64)?;
    let header: JwtHeader = serde_json::from_slice(&header_bytes)
        .map_err(|e| Error::malformed("OIDC JWT header", e))?;
    if header.crit.as_ref().is_some_and(|c| !c.is_empty()) {
        return Err(Error::NotAuthorized(
            "OIDC JWT uses unsupported critical header parameters".into(),
        ));
    }
    let alg = OidcAlgorithm::parse(&header.alg)?;

    let sig_bytes = decode_jwt_b64url("OIDC JWT signature", sig_b64)?;
    let signing_input_len = header_b64.len() + 1 + payload_b64.len();
    let signing_input = &token.as_bytes()[..signing_input_len];

    let candidates: Vec<&Jwk> = jwks
        .keys
        .iter()
        .filter(|k| jwk_matches_header(k, alg, header.kid.as_deref()))
        .collect();
    if candidates.is_empty() {
        return Err(Error::NotAuthorized(
            "no matching signing key found in pinned JwkSet".into(),
        ));
    }

    let mut verified_sig = false;
    let mut last_err = Error::BadSignature("OIDC JWT");
    for jwk in candidates {
        let res = match alg {
            OidcAlgorithm::Rs256 => verify_rs256(jwk, signing_input, &sig_bytes),
            OidcAlgorithm::Es256 => verify_es256(jwk, signing_input, &sig_bytes),
        };
        match res {
            Ok(()) => {
                verified_sig = true;
                break;
            }
            Err(e) => last_err = e,
        }
    }
    if !verified_sig {
        return Err(last_err);
    }

    let payload_bytes = decode_jwt_b64url("OIDC JWT payload", payload_b64)?;
    let claims: OidcClaims = serde_json::from_slice(&payload_bytes)
        .map_err(|e| Error::malformed("OIDC JWT claims", e))?;
    validate_oidc_claims(&claims, opts)?;
    Ok(claims)
}

/// Linear-time glob pattern matcher supporting `*` and `?` over Unicode scalar
/// values. Empty pattern or empty subject never matches.
#[must_use]
pub fn matches_subject_pattern(pattern: &str, subject: &str) -> bool {
    if pattern.is_empty() || subject.is_empty() {
        return false;
    }
    let pat: Vec<char> = pattern.chars().collect();
    let txt: Vec<char> = subject.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_pat_idx, mut star_txt_idx) = (None, 0usize);

    while ti < txt.len() {
        if pi < pat.len() && (pat[pi] == '?' || pat[pi] == txt[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pat.len() && pat[pi] == '*' {
            star_pat_idx = Some(pi);
            star_txt_idx = ti;
            pi += 1;
        } else if let Some(sp) = star_pat_idx {
            pi = sp + 1;
            star_txt_idx += 1;
            ti = star_txt_idx;
        } else {
            return false;
        }
    }
    while pi < pat.len() && pat[pi] == '*' {
        pi += 1;
    }
    pi == pat.len()
}

/// Policy mapping verified OIDC workload identities to scoped vault access
/// and ephemeral machine bundle issuance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkloadPolicy {
    /// Policy name.
    pub name: String,
    /// Expected exact OIDC issuer (`iss`).
    pub issuer: String,
    /// Glob pattern matched against verified `sub` claim (`*` and `?`).
    pub subject_pattern: String,
    /// Expected OIDC audience (`aud`).
    pub audience: String,
    /// Vaults this workload may access.
    pub allowed_vaults: Vec<VaultRef>,
    /// Maximum ephemeral credential / bundle TTL in seconds (`1..=bundle::MAX_TTL`).
    pub max_ttl_secs: u64,
    /// Optional extra exact-match string claims required in the verified JWT.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub required_claims: BTreeMap<String, String>,
}

impl WorkloadPolicy {
    /// Validates the policy definition itself.
    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty()
            || self.issuer.trim().is_empty()
            || self.issuer.chars().any(char::is_whitespace)
            || self.subject_pattern.trim().is_empty()
            || self.audience.trim().is_empty()
        {
            return Err(Error::malformed(
                "workload policy",
                "name, issuer, subjectPattern, and audience must be non-empty",
            ));
        }
        if self.allowed_vaults.is_empty() {
            return Err(Error::malformed(
                "workload policy",
                "allowedVaults must contain at least one vault",
            ));
        }
        if self.max_ttl_secs == 0 || self.max_ttl_secs > bundle::MAX_TTL {
            return Err(Error::Protocol(format!(
                "workload policy maxTtlSecs must be 1..={}",
                bundle::MAX_TTL
            )));
        }
        Ok(())
    }

    /// Returns whether `subject` matches [`Self::subject_pattern`].
    #[must_use]
    pub fn matches_subject(&self, subject: &str) -> bool {
        matches_subject_pattern(&self.subject_pattern, subject)
    }

    /// Evaluates pre-verified [`OidcClaims`] against this policy for `vault` and
    /// computes the scoped [`WorkloadGrant`].
    pub fn authorize_claims(
        &self,
        claims: &OidcClaims,
        vault: &VaultRef,
        requested_ttl_secs: Option<u64>,
        now: u64,
    ) -> Result<WorkloadGrant> {
        self.validate()?;
        if claims.iss != self.issuer {
            return Err(Error::NotAuthorized(format!(
                "issuer {:?} rejected by policy {:?}",
                claims.iss, self.name
            )));
        }
        if !claims.aud.iter().any(|a| a == &self.audience) {
            return Err(Error::NotAuthorized(format!(
                "audience {:?} rejected by policy {:?}",
                claims.aud, self.name
            )));
        }
        if !self.matches_subject(&claims.sub) {
            return Err(Error::NotAuthorized(format!(
                "subject {:?} does not match policy pattern {:?}",
                claims.sub, self.subject_pattern
            )));
        }
        for (claim_key, expected_val) in &self.required_claims {
            let actual = claims
                .extra
                .get(claim_key)
                .and_then(serde_json::Value::as_str);
            if actual != Some(expected_val.as_str()) {
                return Err(Error::NotAuthorized(format!(
                    "required claim {claim_key:?} did not match expected value"
                )));
            }
        }
        if !self.allowed_vaults.contains(vault) {
            return Err(Error::NotAuthorized(format!(
                "vault {vault} is not permitted by workload policy {:?}",
                self.name
            )));
        }
        let ttl_secs = match requested_ttl_secs {
            Some(0) => {
                return Err(Error::Protocol(
                    "requested TTL must be at least 1 second".into(),
                ));
            }
            Some(req) => req.min(self.max_ttl_secs),
            None => self.max_ttl_secs,
        };
        let expires_at = now
            .checked_add(ttl_secs)
            .ok_or_else(|| Error::Protocol("workload grant expiry overflows".into()))?;
        Ok(WorkloadGrant {
            policy: self.name.clone(),
            issuer: claims.iss.clone(),
            subject: claims.sub.clone(),
            audience: self.audience.clone(),
            vault: vault.clone(),
            issued_at: now,
            expires_at,
            ttl_secs,
            claims: claims.clone(),
        })
    }

    /// Verifies `token` against `jwks` and evaluates it against this policy
    /// for `vault` in one step.
    pub fn authorize_jwt(
        &self,
        token: &str,
        jwks: &JwkSet,
        vault: &VaultRef,
        requested_ttl_secs: Option<u64>,
        clock_skew_secs: u64,
        now: u64,
    ) -> Result<WorkloadGrant> {
        self.validate()?;
        let mut opts = OidcVerificationOptions::new(&self.issuer, &self.audience, now);
        opts.expected_subject_pattern = Some(self.subject_pattern.clone());
        opts.clock_skew_secs = clock_skew_secs;
        let claims = verify_oidc_jwt(token, jwks, &opts)?;
        self.authorize_claims(&claims, vault, requested_ttl_secs, now)
    }
}

/// Authorized scoped access grant produced by [`WorkloadPolicy::authorize_jwt`]
/// or [`WorkloadPolicy::authorize_claims`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkloadGrant {
    /// Policy that approved the grant.
    pub policy: String,
    /// Verified OIDC issuer.
    pub issuer: String,
    /// Verified OIDC subject.
    pub subject: String,
    /// Verified audience.
    pub audience: String,
    /// Authorized target vault.
    pub vault: VaultRef,
    /// Issuance timestamp in Unix seconds.
    pub issued_at: u64,
    /// Expiry timestamp in Unix seconds.
    pub expires_at: u64,
    /// Effective TTL in seconds (`<= policy.max_ttl_secs`).
    pub ttl_secs: u64,
    /// Verified OIDC claims.
    pub claims: OidcClaims,
}

/// Inputs for sans-IO scoped ephemeral machine / bundle issuance via
/// [`issue_workload_bundle`].
#[derive(Debug)]
pub struct IssueWorkloadBundle<'a> {
    /// Workload policy authorizing the issuance.
    pub policy: &'a WorkloadPolicy,
    /// Untrusted OIDC JWT supplied by the workload.
    pub oidc_token: &'a str,
    /// Caller-pinned JWKS of the OIDC issuer.
    pub jwks: &'a JwkSet,
    /// Target vault reference.
    pub vault: &'a VaultRef,
    /// Current vault epoch.
    pub epoch: u64,
    /// Scoped environment variables extracted from the vault.
    pub env: &'a BTreeMap<String, String>,
    /// Issuing full device identity.
    pub issuer: &'a LocalIdentity,
    /// Issuing account's root record.
    pub issuer_root: &'a RootRecord,
    /// Issuing device's certificate.
    pub issuer_device: &'a DeviceRecord,
    /// Certificates above the issuing device, if vouched.
    pub issuer_chain: &'a [DeviceRecord],
    /// Optional workload-supplied machine public key; when `None`, an ephemeral
    /// machine keypair is generated.
    pub ephemeral_machine: Option<&'a MachinePublic>,
    /// Optional requested bundle TTL in seconds (capped by `policy.max_ttl_secs`).
    pub requested_ttl_secs: Option<u64>,
    /// Clock skew allowance in seconds.
    pub clock_skew_secs: u64,
    /// Current wall-clock time in Unix seconds.
    pub now: u64,
}

/// Result of [`issue_workload_bundle`]: verified grant, sealed post-quantum
/// [`Bundle`], and ephemeral machine identity.
pub struct IssuedWorkloadBundle {
    /// Verified OIDC authorization grant.
    pub grant: WorkloadGrant,
    /// Machine device identifier the bundle is addressed to.
    pub machine_id: DeviceId,
    /// Public keys of the ephemeral machine.
    pub machine_public: MachinePublic,
    /// Ephemeral machine private keys when generated on the workload's behalf.
    pub machine_keys: Option<DeviceKeys>,
    /// Signed, X-Wing + ChaCha20-Poly1305 sealed bundle.
    pub bundle: Bundle,
    /// Trust anchor of the issuing account.
    pub trust_anchor: TrustAnchor,
}

impl fmt::Debug for IssuedWorkloadBundle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IssuedWorkloadBundle")
            .field("grant", &self.grant)
            .field("machine_id", &self.machine_id)
            .field("machine_public", &self.machine_public)
            .field(
                "machine_keys",
                &self.machine_keys.as_ref().map(|_| "<redacted>"),
            )
            .field("trust_anchor", &self.trust_anchor)
            .finish_non_exhaustive()
    }
}

/// Verifies `args.oidc_token` against `args.jwks` and `args.policy`, validates
/// `args.env` via [`env_policy`], and seals a scoped ephemeral [`Bundle`].
pub fn issue_workload_bundle(args: &IssueWorkloadBundle<'_>) -> Result<IssuedWorkloadBundle> {
    let grant = args.policy.authorize_jwt(
        args.oidc_token,
        args.jwks,
        args.vault,
        args.requested_ttl_secs,
        args.clock_skew_secs,
        args.now,
    )?;

    let (machine_keys, machine_public) = if let Some(pub_key) = args.ephemeral_machine {
        (None, pub_key.clone())
    } else {
        let keys = DeviceKeys::generate();
        let pub_key = MachinePublic::of(&keys);
        (Some(keys), pub_key)
    };
    let machine_id = machine_public.id();

    let bundle = bundle::seal(&SealBundle {
        vault: args.vault.as_str(),
        epoch: args.epoch,
        env: args.env,
        issuer: args.issuer,
        issuer_root: args.issuer_root,
        issuer_device: args.issuer_device,
        issuer_chain: args.issuer_chain,
        recipient: &machine_public,
        now: args.now,
        ttl: grant.ttl_secs,
    })?;

    let trust_anchor =
        TrustAnchor::for_root(&args.issuer.did, args.issuer_root.root_key.as_slice());

    Ok(IssuedWorkloadBundle {
        grant,
        machine_id,
        machine_public,
        machine_keys,
        bundle,
        trust_anchor,
    })
}

/// Mapping from a Dern vault secret key/field to a Kubernetes `Secret.data` key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct K8sSecretKeyMapping {
    /// Target key in the Kubernetes `Secret` (`data[<secret_key>]`).
    pub secret_key: String,
    /// Remote item or secret name inside the Dern vault (`remoteRef.key`).
    pub remote_key: String,
    /// Optional field/property inside the Dern item (`remoteRef.property`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub property: Option<String>,
}

/// Configuration for generating Kubernetes External Secrets Operator
/// `SecretStore` and `ExternalSecret` YAML manifests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct K8sExternalSecretConfig {
    /// Target Kubernetes namespace (RFC 1123 label).
    pub namespace: String,
    /// `ExternalSecret` resource name.
    pub external_secret_name: String,
    /// `SecretStore` resource name.
    pub secret_store_name: String,
    /// Target Kubernetes `Secret` name created by ESO.
    pub target_secret_name: String,
    /// Refresh interval string (e.g. `"15m"` or `"1h"`).
    pub refresh_interval: String,
    /// Dern vault reference (`at:space/...`).
    pub vault: VaultRef,
    /// HTTPS (or loopback HTTP for local tests) URL of the Dern webhook secret provider.
    pub provider_url: String,
    /// Kubernetes `ServiceAccount` name whose projected OIDC token authenticates the store.
    pub service_account_name: String,
    /// Optional OIDC audience configured on the projected `ServiceAccount` token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oidc_audience: Option<String>,
    /// Key mappings (`data[]` entries). If empty, renders a `dataFrom` extract rule.
    #[serde(default)]
    pub keys: Vec<K8sSecretKeyMapping>,
}

fn validate_k8s_label(what: &'static str, s: &str) -> Result<()> {
    if s.is_empty()
        || s.len() > 63
        || s.starts_with('-')
        || s.ends_with('-')
        || !s
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(Error::malformed(
            what,
            format!("{s:?} is not a valid Kubernetes RFC 1123 label"),
        ));
    }
    Ok(())
}

fn validate_k8s_subdomain(what: &'static str, s: &str) -> Result<()> {
    if s.is_empty()
        || s.len() > 253
        || s.split('.')
            .any(|part| validate_k8s_label(what, part).is_err())
    {
        return Err(Error::malformed(
            what,
            format!("{s:?} is not a valid Kubernetes RFC 1123 subdomain name"),
        ));
    }
    Ok(())
}

fn validate_k8s_data_key(what: &'static str, s: &str) -> Result<()> {
    if s.is_empty()
        || s.len() > 253
        || s == "."
        || s == ".."
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(Error::malformed(
            what,
            format!("{s:?} is not a valid Kubernetes Secret key"),
        ));
    }
    Ok(())
}

fn validate_yaml_scalar_str(what: &'static str, s: &str) -> Result<()> {
    if s.is_empty()
        || s.len() > 512
        || s.chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return Err(Error::malformed(what, "invalid or control characters"));
    }
    Ok(())
}

fn validate_duration_str(s: &str) -> Result<()> {
    if s.is_empty()
        || s.len() > 32
        || !s
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b's' | b'm' | b'h'))
        || !s.bytes().next().is_some_and(|b| b.is_ascii_digit())
        || !s
            .bytes()
            .last()
            .is_some_and(|b| matches!(b, b's' | b'm' | b'h'))
    {
        return Err(Error::malformed(
            "refreshInterval",
            format!("{s:?} must be a duration such as 15m or 1h"),
        ));
    }
    Ok(())
}

fn validate_provider_url(raw: &str) -> Result<()> {
    if raw.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(Error::malformed(
            "providerUrl",
            "must not contain whitespace or control characters",
        ));
    }
    let parsed = Url::parse(raw).map_err(|e| Error::malformed("providerUrl", e))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(Error::malformed(
            "providerUrl",
            "embedded credentials are not allowed",
        ));
    }
    let is_loopback = matches!(parsed.host(), Some(Host::Domain(d)) if d.eq_ignore_ascii_case("localhost"))
        || matches!(parsed.host(), Some(Host::Ipv4(ip)) if ip.is_loopback())
        || matches!(parsed.host(), Some(Host::Ipv6(ip)) if ip.is_loopback());
    match parsed.scheme() {
        "https" => {}
        "http" if is_loopback => {}
        _ => {
            return Err(Error::malformed(
                "providerUrl",
                "must use https:// (or loopback http:// for local testing)",
            ));
        }
    }
    Ok(())
}

/// The ESO template for the requested key, encoded as a JSON string.
const REMOTE_KEY_TEMPLATE: &str = "{{ .remoteRef.key | toJson }}";

fn yaml_quote(s: &str) -> String {
    serde_json::to_string(s).expect("string serializes as JSON/YAML double-quoted scalar")
}

fn validate_k8s_config(config: &K8sExternalSecretConfig) -> Result<()> {
    validate_k8s_label("namespace", &config.namespace)?;
    validate_k8s_subdomain("externalSecretName", &config.external_secret_name)?;
    validate_k8s_subdomain("secretStoreName", &config.secret_store_name)?;
    validate_k8s_subdomain("targetSecretName", &config.target_secret_name)?;
    validate_k8s_subdomain("serviceAccountName", &config.service_account_name)?;
    validate_duration_str(&config.refresh_interval)?;
    validate_provider_url(&config.provider_url)?;
    if let Some(aud) = &config.oidc_audience {
        validate_yaml_scalar_str("oidcAudience", aud)?;
    }
    for mapping in &config.keys {
        validate_k8s_data_key("secretKey", &mapping.secret_key)?;
        validate_yaml_scalar_str("remoteKey", &mapping.remote_key)?;
        if let Some(prop) = &mapping.property {
            validate_yaml_scalar_str("property", prop)?;
        }
    }
    Ok(())
}

/// Renders a Kubernetes External Secrets Operator `SecretStore` CRD YAML
/// configured to call a Dern webhook secret provider using a Kubernetes
/// `ServiceAccount` OIDC token.
pub fn render_k8s_secret_store_yaml(config: &K8sExternalSecretConfig) -> Result<String> {
    validate_k8s_config(config)?;
    let mut out = String::new();
    let _ = writeln!(out, "apiVersion: external-secrets.io/v1beta1");
    let _ = writeln!(out, "kind: SecretStore");
    let _ = writeln!(out, "metadata:");
    let _ = writeln!(out, "  name: {}", yaml_quote(&config.secret_store_name));
    let _ = writeln!(out, "  namespace: {}", yaml_quote(&config.namespace));
    let _ = writeln!(out, "spec:");
    let _ = writeln!(out, "  provider:");
    let _ = writeln!(out, "    webhook:");
    let _ = writeln!(out, "      url: {}", yaml_quote(&config.provider_url));
    let _ = writeln!(out, "      method: \"POST\"");
    let _ = writeln!(out, "      headers:");
    let _ = writeln!(out, "        Content-Type: \"application/json\"");
    let _ = writeln!(
        out,
        "        Authorization: \"Bearer {{{{ .oidcToken }}}}\""
    );
    // ESO fills the body with Go templates and does not escape what it puts
    // in. `toJson` makes the key a JSON string, quotes included, so a key
    // cannot close it and add its own `vault` or other fields.
    let body_json = format!(
        "{{\"vault\":{},\"key\":{REMOTE_KEY_TEMPLATE}}}",
        yaml_quote(config.vault.as_str())
    );
    let _ = writeln!(out, "      body: {}", yaml_quote(&body_json));
    let _ = writeln!(out, "      result:");
    let _ = writeln!(out, "        jsonPath: \"$.data\"");
    let _ = writeln!(out, "      secrets:");
    let _ = writeln!(out, "        - name: \"oidcToken\"");
    let _ = writeln!(out, "          secretRef:");
    let token_secret = format!("{}-oidc-token", config.service_account_name);
    let _ = writeln!(out, "            name: {}", yaml_quote(&token_secret));
    let _ = writeln!(out, "            key: \"token\"");
    if let Some(aud) = &config.oidc_audience {
        let _ = writeln!(out, "      # Expected OIDC audience: {aud}");
    }
    Ok(out)
}

/// Renders combined Kubernetes External Secrets Operator `SecretStore` and
/// `ExternalSecret` CRD YAML manifests separated by `---`.
pub fn render_k8s_external_secret_yaml(config: &K8sExternalSecretConfig) -> Result<String> {
    let mut out = render_k8s_secret_store_yaml(config)?;
    let _ = writeln!(out, "---");
    let _ = writeln!(out, "apiVersion: external-secrets.io/v1beta1");
    let _ = writeln!(out, "kind: ExternalSecret");
    let _ = writeln!(out, "metadata:");
    let _ = writeln!(out, "  name: {}", yaml_quote(&config.external_secret_name));
    let _ = writeln!(out, "  namespace: {}", yaml_quote(&config.namespace));
    let _ = writeln!(out, "spec:");
    let _ = writeln!(
        out,
        "  refreshInterval: {}",
        yaml_quote(&config.refresh_interval)
    );
    let _ = writeln!(out, "  secretStoreRef:");
    let _ = writeln!(out, "    name: {}", yaml_quote(&config.secret_store_name));
    let _ = writeln!(out, "    kind: \"SecretStore\"");
    let _ = writeln!(out, "  target:");
    let _ = writeln!(out, "    name: {}", yaml_quote(&config.target_secret_name));
    let _ = writeln!(out, "    creationPolicy: \"Owner\"");
    if config.keys.is_empty() {
        let _ = writeln!(out, "  dataFrom:");
        let _ = writeln!(out, "    - extract:");
        let _ = writeln!(out, "        key: {}", yaml_quote(config.vault.as_str()));
    } else {
        let _ = writeln!(out, "  data:");
        for mapping in &config.keys {
            let _ = writeln!(out, "    - secretKey: {}", yaml_quote(&mapping.secret_key));
            let _ = writeln!(out, "      remoteRef:");
            let _ = writeln!(out, "        key: {}", yaml_quote(&mapping.remote_key));
            if let Some(prop) = &mapping.property {
                let _ = writeln!(out, "        property: {}", yaml_quote(prop));
            }
        }
    }
    Ok(out)
}

/// JSON webhook secret-provider payload returned to Kubernetes External Secrets
/// or OIDC workload secret consumers.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretProviderResponse {
    /// Protocol schema identifier ([`SECRET_PROVIDER_SCHEMA`]).
    pub schema: String,
    /// Source Dern vault reference.
    pub vault: String,
    /// Verified OIDC subject (`sub`).
    pub subject: String,
    /// Authorizing workload policy name.
    pub policy: String,
    /// Issuance timestamp in Unix seconds.
    pub issued_at: u64,
    /// Expiration timestamp in Unix seconds.
    pub expires_at: u64,
    /// Resolved secret key-value map (`$.data`).
    pub data: BTreeMap<String, String>,
}

impl fmt::Debug for SecretProviderResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretProviderResponse")
            .field("schema", &self.schema)
            .field("vault", &self.vault)
            .field("subject", &self.subject)
            .field("policy", &self.policy)
            .field("issued_at", &self.issued_at)
            .field("expires_at", &self.expires_at)
            .field("data", &"<redacted>")
            .finish()
    }
}

impl Zeroize for SecretProviderResponse {
    fn zeroize(&mut self) {
        self.schema.zeroize();
        self.vault.zeroize();
        self.subject.zeroize();
        self.policy.zeroize();
        self.issued_at.zeroize();
        self.expires_at.zeroize();
        for v in self.data.values_mut() {
            v.zeroize();
        }
        self.data.clear();
    }
}

impl Drop for SecretProviderResponse {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for SecretProviderResponse {}

/// Validates keys/values and renders the JSON webhook secret-provider response
/// for `grant` and `secrets` inside a [`Zeroizing`] buffer.
pub fn render_secret_provider_response(
    grant: &WorkloadGrant,
    secrets: &BTreeMap<String, String>,
) -> Result<Zeroizing<String>> {
    for (k, v) in secrets {
        validate_k8s_data_key("secret key", k)?;
        if env_policy::is_dern_var(k) || env_policy::is_forbidden(k) {
            return Err(Error::NotAuthorized(format!("forbidden secret key {k:?}")));
        }
        env_policy::validate_value(k, v)?;
    }
    let resp = SecretProviderResponse {
        schema: SECRET_PROVIDER_SCHEMA.into(),
        vault: grant.vault.as_str().into(),
        subject: grant.subject.clone(),
        policy: grant.policy.clone(),
        issued_at: grant.issued_at,
        expires_at: grant.expires_at,
        data: secrets.clone(),
    };
    let json = serde_json::to_string(&resp).map_err(|e| Error::malformed("secret response", e))?;
    Ok(Zeroizing::new(json))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bundle::ReplayGuard;
    use crate::cert;
    use crate::encoding::unb64;
    use crate::keys::{AccountKeys, DeviceKind};
    use p256::ecdsa::SigningKey as P256SigningKey;
    use p256::ecdsa::signature::Signer as _;
    use p256::elliptic_curve::Generate as _;
    use ring::rand::SystemRandom;
    use ring::signature::{RSA_PKCS1_SHA256, RsaKeyPair};

    // Non-secret RSA-2048 PKCS#1 test vector from ring's own public test suite.
    const RSA_PKCS1_B64: &str = concat!(
        "MIIEpAIBAAKCAQEAzqgEdTJMHcg0eCeBjaWLrAadNBnGFKbqGsajtRDc1yzFFpVJ",
        "Ben++QjUXhMAat8n1Gen2DwRHRpd8V7yk3ca77kgAypbuYn45PXhsFCT0/Ew+YTA",
        "encqNoP03G+yipaBWzISPM3ROVTxnVuLJKED53GjTDKHVcZe1k4ZJP/QTTCyFCzC",
        "YvbgBI/vbbxlLyFHnqHEsdZtKPTUbvcYXjkMv6LgI4BYLzGIu5TrvwXTFIegmv8B",
        "/LtM1L/R8Kgzs4wRgTyENgu1PH1EgQMcQLrYcTu2uDXLCAmO0VujHuS6coqMjhD3",
        "KU4bQWO3ruVyd7/Ygab51D4CxpJao6BD+3+3jQIDJgRFAoIBAAmXY0xHfBoDnUTI",
        "ELKqo8eGKwuI03CCcuHhX2b8k4lwn4oR8+pqWvfv+i0BwYnFDw1by+P6Jy5Wz8Sk",
        "4dOIqdzWXfhiiQJVbItrtqZBcJtaNd0mIsc9RkC/oTWdDnbh8hn44z65vQtZ7BmO",
        "svzKrgNGvYtAHhLjxny2KVacGFouDzWi90FkTBzKXrsTnXeomilT/F4wBIwOYZ8H",
        "yNIdHla4rwcZPQ/fP0nNSfLvMTi1E4hi8UcL0tFuNKK553d6bIyNTLlLTotdYWzV",
        "OTdT57DzHMfaVZuo6Y2IiRTjNHc7r0mK2I2WMetf4y5TpBRb8LpUi/KwpQxj9nsU",
        "45ijSw0CgYEA82ThbvEgF+yVsZIwjAHgh87mGatQpdU3zAGEHckrMLzvDZ8sa71d",
        "wQvfW59sNUpPnyEFIMqnK09cNrjTPxAyTFWVYUGJHkW4S0n1nqW/rG/6OJAKylCZ",
        "r80C9qglfEHOW7LkFTgytcIvkes4n6IDXDz5szdFMcSDyzDOsAclmx0CgYEA2VwJ",
        "lfq9/LzP5j4PMmL4BoaatXHheT6XI0y7m9S2hyp2lTiZVc9s5yRTRaXfgCH32VGV",
        "Y6+8Jmf1MR+tCT3iwCzQaRCbYw1o4792f4p4imrderGZ8tj2pAt8GRDZ2rUqyA0N",
        "MzqsqzIakwnciE3dTbY3oMERWuPAjvpoP5nrczECgYEA1Pfvn5vpR7qdGzvOWeVg",
        "iDmh5GRVPhttET0PY2dYu7RzqJ+ZSYNurUC28xTu46wiRNe283noPzDhd4OtaNUI",
        "aJeInAUcJuFVikoiC/wkKZWGBkS116PvUTrGErnGwKICG7a5zefb0h/lhYdGx5Vj",
        "6bq30GtDqrQ6Clyvq0UZpmECgYA9sjhvF08uo+9La9FgF0nOLWr6i+NfBRF4Yh8W",
        "ojrTbroDwHMTY4kkGWnluH7bD8vPGgvW4a7pe64fLZeqvhmxfb59lJLNtooIl/Vy",
        "NQ6EbGaWYNyXjFBo2lmFJPyooTY1jT5fj2rVz3jZCJyT9HMYkWLOD4xJAqGZArYz",
        "s+aSbQKBgQDdyXEYPc80UMQ+Broq8yN57t6y1nhRP7cGt1oAYJgVQEH0sJ5r44XU",
        "sl2A7CQciZ5KmGoXsKEh2quRoeT8WhgCpwdN8/s/dmHw4cl3meNtId6TfMQglYXb",
        "MKVq8KIo4AEDbteSYl5TaM4QFXSi6XZ/BzOJSfCv3zWM7NGMbW8/VQ=="
    );

    fn sign_es256_jwt(
        signing_key: &P256SigningKey,
        kid: Option<&str>,
        claims: &serde_json::Value,
    ) -> String {
        let mut header = serde_json::json!({ "alg": "ES256", "typ": "JWT" });
        if let Some(k) = kid {
            header["kid"] = serde_json::json!(k);
        }
        let h_b64 = b64(&serde_json::to_vec(&header).unwrap());
        let p_b64 = b64(&serde_json::to_vec(claims).unwrap());
        let signing_input = format!("{h_b64}.{p_b64}");
        let sig: P256Signature = signing_key.sign(signing_input.as_bytes());
        format!("{signing_input}.{}", b64(&sig.to_bytes()))
    }

    fn sign_rs256_jwt(pair: &RsaKeyPair, kid: Option<&str>, claims: &serde_json::Value) -> String {
        let mut header = serde_json::json!({ "alg": "RS256", "typ": "JWT" });
        if let Some(k) = kid {
            header["kid"] = serde_json::json!(k);
        }
        let h_b64 = b64(&serde_json::to_vec(&header).unwrap());
        let p_b64 = b64(&serde_json::to_vec(claims).unwrap());
        let signing_input = format!("{h_b64}.{p_b64}");
        let mut sig = vec![0u8; pair.public().modulus_len()];
        pair.sign(
            &RSA_PKCS1_SHA256,
            &SystemRandom::new(),
            signing_input.as_bytes(),
            &mut sig,
        )
        .unwrap();
        format!("{signing_input}.{}", b64(&sig))
    }

    #[test]
    fn verifies_es256_and_rs256_jwts_and_rejects_alg_none_and_bad_claims() {
        let now = 1_700_000_000u64;
        let ec_sk = P256SigningKey::generate();
        let ec_jwk =
            Jwk::from_p256_verifying_key(Some("ec-1".into()), ec_sk.verifying_key()).unwrap();

        let rsa_der = unb64(&RSA_PKCS1_B64.replace('+', "-").replace('/', "_")).unwrap();
        let rsa_pair = RsaKeyPair::from_der(&rsa_der).unwrap();
        let rsa_comps = RsaPublicKeyComponents::<Vec<u8>>::from(rsa_pair.public());
        let rsa_jwk = Jwk::rsa(Some("rsa-1".into()), &rsa_comps.n, &rsa_comps.e);

        let jwks = JwkSet {
            keys: vec![ec_jwk, rsa_jwk],
        };

        let valid_claims = serde_json::json!({
            "iss": "https://token.actions.githubusercontent.com",
            "sub": "repo:rawkode-academy/rawkode-academy:ref:refs/heads/main",
            "aud": "dern-workload",
            "nbf": now - 10,
            "exp": now + 300,
            "environment": "production",
        });

        let opts = OidcVerificationOptions::new(
            "https://token.actions.githubusercontent.com",
            "dern-workload",
            now,
        );

        let p256_jwt = sign_es256_jwt(&ec_sk, Some("ec-1"), &valid_claims);
        let verified_ec = verify_oidc_jwt(&p256_jwt, &jwks, &opts).unwrap();
        assert_eq!(
            verified_ec.sub,
            "repo:rawkode-academy/rawkode-academy:ref:refs/heads/main"
        );

        let rs_jwt = sign_rs256_jwt(&rsa_pair, Some("rsa-1"), &valid_claims);
        let verified_rs = verify_oidc_jwt(&rs_jwt, &jwks, &opts).unwrap();
        assert_eq!(
            verified_rs.iss,
            "https://token.actions.githubusercontent.com"
        );

        // Reject alg=none.
        let none_hdr = b64(br#"{"alg":"none","typ":"JWT"}"#);
        let none_pay = b64(&serde_json::to_vec(&valid_claims).unwrap());
        let none_jwt = format!("{none_hdr}.{none_pay}.");
        assert!(verify_oidc_jwt(&none_jwt, &jwks, &opts).is_err());

        // Reject alg=HS256.
        let hs_hdr = b64(br#"{"alg":"HS256","typ":"JWT"}"#);
        let hs_jwt = format!("{hs_hdr}.{none_pay}.{}", b64(b"fake-mac"));
        assert!(verify_oidc_jwt(&hs_jwt, &jwks, &opts).is_err());

        // Reject tampered payload / bad signature.
        let parts: Vec<&str> = p256_jwt.split('.').collect();
        let mut tampered_claims = valid_claims.clone();
        tampered_claims["sub"] = serde_json::json!("repo:evil/evil:ref:refs/heads/main");
        let tampered_pay = b64(&serde_json::to_vec(&tampered_claims).unwrap());
        let tampered_jwt = format!("{}.{}.{}", parts[0], tampered_pay, parts[2]);
        assert!(verify_oidc_jwt(&tampered_jwt, &jwks, &opts).is_err());

        // Reject wrong kid.
        let wrong_kid = sign_es256_jwt(&ec_sk, Some("ec-missing"), &valid_claims);
        assert!(verify_oidc_jwt(&wrong_kid, &jwks, &opts).is_err());

        // Reject wrong issuer / audience.
        let mut bad_iss = valid_claims.clone();
        bad_iss["iss"] = serde_json::json!("https://evil.example");
        assert!(
            verify_oidc_jwt(
                &sign_es256_jwt(&ec_sk, Some("ec-1"), &bad_iss),
                &jwks,
                &opts
            )
            .is_err()
        );

        let mut bad_aud = valid_claims.clone();
        bad_aud["aud"] = serde_json::json!(["other-service"]);
        assert!(
            verify_oidc_jwt(
                &sign_es256_jwt(&ec_sk, Some("ec-1"), &bad_aud),
                &jwks,
                &opts
            )
            .is_err()
        );
    }

    #[test]
    fn enforces_exp_nbf_clock_skew_and_rejects_crit_header() {
        let now = 1_700_000_000u64;
        let ec_sk = P256SigningKey::generate();
        let jwks = JwkSet {
            keys: vec![
                Jwk::from_p256_verifying_key(Some("ec-1".into()), ec_sk.verifying_key()).unwrap(),
            ],
        };
        let valid_claims = serde_json::json!({
            "iss": "https://issuer.example",
            "sub": "worker-1",
            "aud": "dern",
            "nbf": now - 10,
            "exp": now + 300,
        });
        let opts = OidcVerificationOptions::new("https://issuer.example", "dern", now);

        let mut expired = valid_claims.clone();
        expired["exp"] = serde_json::json!(now - 60);
        assert!(
            verify_oidc_jwt(
                &sign_es256_jwt(&ec_sk, Some("ec-1"), &expired),
                &jwks,
                &opts
            )
            .is_err()
        );

        let mut skew_ok_exp = valid_claims.clone();
        skew_ok_exp["exp"] = serde_json::json!(now - 30);
        assert!(
            verify_oidc_jwt(
                &sign_es256_jwt(&ec_sk, Some("ec-1"), &skew_ok_exp),
                &jwks,
                &opts
            )
            .is_ok()
        );

        let mut future_nbf = valid_claims.clone();
        future_nbf["nbf"] = serde_json::json!(now + 120);
        assert!(
            verify_oidc_jwt(
                &sign_es256_jwt(&ec_sk, Some("ec-1"), &future_nbf),
                &jwks,
                &opts
            )
            .is_err()
        );

        let ok_jwt = sign_es256_jwt(&ec_sk, Some("ec-1"), &valid_claims);
        let parts: Vec<&str> = ok_jwt.split('.').collect();
        let crit_hdr = b64(br#"{"alg":"ES256","kid":"ec-1","crit":["b64"]}"#);
        let crit_input = format!("{crit_hdr}.{}", parts[1]);
        let crit_sig: P256Signature = ec_sk.sign(crit_input.as_bytes());
        let crit_jwt = format!("{crit_input}.{}", b64(&crit_sig.to_bytes()));
        assert!(verify_oidc_jwt(&crit_jwt, &jwks, &opts).is_err());
    }

    #[test]
    fn workload_policy_issues_scoped_bundle_and_renders_k8s_and_webhook_payloads() {
        let now = 1_700_000_000u64;
        let vault_prod =
            VaultRef::parse("at:space/did:plc:alice/academy.rawkode.dern.vault/prod").unwrap();
        let vault_other =
            VaultRef::parse("at:space/did:plc:alice/academy.rawkode.dern.vault/dev").unwrap();

        let ec_sk = P256SigningKey::generate();
        let jwks = JwkSet {
            keys: vec![
                Jwk::from_p256_verifying_key(Some("ci-key".into()), ec_sk.verifying_key()).unwrap(),
            ],
        };
        let claims = serde_json::json!({
            "iss": "https://issuer.example",
            "sub": "system:serviceaccount:prod:api-worker",
            "aud": ["dern-secrets"],
            "exp": now + 600,
            "nbf": now - 5,
            "environment": "prod",
        });
        let jwt = sign_es256_jwt(&ec_sk, Some("ci-key"), &claims);

        let policy = WorkloadPolicy {
            name: "prod-api".into(),
            issuer: "https://issuer.example".into(),
            subject_pattern: "system:serviceaccount:prod:*".into(),
            audience: "dern-secrets".into(),
            allowed_vaults: vec![vault_prod.clone()],
            max_ttl_secs: 900,
            required_claims: BTreeMap::from([("environment".into(), "prod".into())]),
        };

        // Disallowed vault fails.
        assert!(
            policy
                .authorize_jwt(&jwt, &jwks, &vault_other, None, 60, now)
                .is_err()
        );

        // Issuer setup and bundle issuance.
        let acct = AccountKeys::generate();
        let dev = DeviceKeys::generate();
        let root_rec = cert::sign_root("did:plc:alice", &acct, 1);
        let dev_rec = cert::certify_device(
            "did:plc:alice",
            acct.root(),
            &dev.public(),
            "laptop",
            DeviceKind::Full,
            1,
        )
        .unwrap();
        let identity = LocalIdentity {
            did: "did:plc:alice".into(),
            device: dev,
            kind: DeviceKind::Full,
            name: "laptop".into(),
            account: None,
        };
        let env = BTreeMap::from([("DATABASE_URL".into(), "postgres://prod/db".into())]);

        let issued = issue_workload_bundle(&IssueWorkloadBundle {
            policy: &policy,
            oidc_token: &jwt,
            jwks: &jwks,
            vault: &vault_prod,
            epoch: 3,
            env: &env,
            issuer: &identity,
            issuer_root: &root_rec,
            issuer_device: &dev_rec,
            issuer_chain: &[],
            ephemeral_machine: None,
            requested_ttl_secs: Some(3600), // clamped to max_ttl_secs = 900
            clock_skew_secs: 60,
            now,
        })
        .unwrap();
        assert_eq!(issued.grant.ttl_secs, 900);

        let (opened_env, _) = bundle::open(
            &issued.bundle,
            issued.machine_keys.as_ref().unwrap(),
            &issued.trust_anchor,
            &ReplayGuard::default(),
            now + 10,
        )
        .unwrap();
        assert_eq!(opened_env, env);

        // JSON webhook secret-provider response.
        let json_payload = render_secret_provider_response(&issued.grant, &env).unwrap();
        let parsed: SecretProviderResponse = serde_json::from_str(&json_payload).unwrap();
        assert_eq!(parsed.schema, SECRET_PROVIDER_SCHEMA);
        assert_eq!(parsed.subject, "system:serviceaccount:prod:api-worker");
        assert_eq!(parsed.data["DATABASE_URL"], "postgres://prod/db");

        // Reject forbidden DERN_* or NUL secret values.
        let bad_env = BTreeMap::from([("DERN_PASSPHRASE".into(), "x".into())]);
        assert!(render_secret_provider_response(&issued.grant, &bad_env).is_err());
    }

    #[test]
    fn renders_k8s_external_secret_yaml_and_rejects_injection() {
        let vault_prod =
            VaultRef::parse("at:space/did:plc:alice/academy.rawkode.dern.vault/prod").unwrap();
        let k8s_cfg = K8sExternalSecretConfig {
            namespace: "prod".into(),
            external_secret_name: "api-secrets".into(),
            secret_store_name: "dern-prod-store".into(),
            target_secret_name: "api-env".into(),
            refresh_interval: "15m".into(),
            vault: vault_prod,
            provider_url: "https://dern.internal/v1/secrets".into(),
            service_account_name: "api-worker".into(),
            oidc_audience: Some("dern-secrets".into()),
            keys: vec![K8sSecretKeyMapping {
                secret_key: "DATABASE_URL".into(),
                remote_key: "postgres".into(),
                property: Some("url".into()),
            }],
        };
        let yaml = render_k8s_external_secret_yaml(&k8s_cfg).unwrap();
        assert!(yaml.contains("kind: SecretStore"));
        assert!(yaml.contains("kind: ExternalSecret"));
        assert!(yaml.contains("secretKey: \"DATABASE_URL\""));

        // A key chosen by whoever writes the ExternalSecret stays inside its
        // JSON string once ESO renders the template, so it cannot replace the
        // pinned vault.
        let store = render_k8s_secret_store_yaml(&k8s_cfg).unwrap();
        let body_line = store
            .lines()
            .find_map(|l| l.trim().strip_prefix("body: "))
            .unwrap();
        let template: String = serde_json::from_str(body_line).unwrap();
        assert!(template.contains(REMOTE_KEY_TEMPLATE));
        let evil_key = r#"x","vault":"at:space/did:plc:mallory/academy.rawkode.dern.vault/other"#;
        let rendered = template.replace(
            REMOTE_KEY_TEMPLATE,
            &serde_json::to_string(evil_key).unwrap(),
        );
        let body: serde_json::Value = serde_json::from_str(&rendered).unwrap();
        assert_eq!(
            body,
            serde_json::json!({
                "vault": "at:space/did:plc:alice/academy.rawkode.dern.vault/prod",
                "key": evil_key,
            })
        );

        let mut bad_url = k8s_cfg.clone();
        bad_url.provider_url = "http://evil.example/secrets".into();
        assert!(render_k8s_external_secret_yaml(&bad_url).is_err());

        let mut bad_ns = k8s_cfg.clone();
        bad_ns.namespace = "prod\ninjected: true".into();
        assert!(render_k8s_external_secret_yaml(&bad_ns).is_err());

        // U+2028 / U+2029 line separators must be rejected in YAML scalar strings.
        let mut bad_aud = k8s_cfg;
        bad_aud.oidc_audience = Some("dern\u{2028}injected: true".into());
        assert!(render_k8s_secret_store_yaml(&bad_aud).is_err());

        // render_secret_provider_response must reject forbidden env keys like LD_PRELOAD.
        let grant = WorkloadGrant {
            vault: VaultRef::parse("at:space/did:plc:alice/academy.rawkode.dern.vault/prod")
                .unwrap(),
            issuer: "https://token.actions.githubusercontent.com".into(),
            subject: "sub".into(),
            audience: "dern-secrets".into(),
            policy: "pol".into(),
            issued_at: 10,
            expires_at: 20,
            ttl_secs: 10,
            claims: OidcClaims {
                iss: "https://token.actions.githubusercontent.com".into(),
                sub: "sub".into(),
                aud: vec!["dern-secrets".into()],
                exp: 20,
                nbf: None,
                iat: Some(10),
                jti: None,
                extra: BTreeMap::new(),
            },
        };
        let forbidden = BTreeMap::from([("LD_PRELOAD".to_owned(), "/tmp/evil.so".to_owned())]);
        assert!(matches!(
            render_secret_provider_response(&grant, &forbidden),
            Err(Error::NotAuthorized(_))
        ));
    }
}
