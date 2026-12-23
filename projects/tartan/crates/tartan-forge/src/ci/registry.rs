//! The registry grant an attempt's image task pushes with, and the quarantine name it may push
//! to.
//!
//! An attempt may push images only under `ci/<attempt_id>` in its own repository, with a grant
//! derived from the attempt's lease token. The grant is good while the attempt is dispatching or
//! running. Once the attempt passes, the ledger promotes each image it pushed there, tagged with
//! the head commit, to the same name without the `ci/<attempt_id>` prefix. Nothing the workload
//! does reaches a real tag by itself.

use sha2::{Digest, Sha256};

/// Prefix of every registry grant, so the gateway can tell one from other credentials.
pub const GRANT_PREFIX: &str = "tartan_ci_";

/// The annotation an image must carry, set to the head commit, to be promoted.
pub const REVISION_ANNOTATION: &str = "org.opencontainers.image.revision";

/// The image name, relative to the repository's path, an attempt pushes under.
#[must_use]
pub fn quarantine_name(attempt_id: &str) -> String {
    format!("ci/{attempt_id}")
}

/// The registry grant for an attempt: `tartan_ci_<attempt_id>_<hex>`, where `<hex>` is a
/// SHA-256 of the attempt's lease token, which never leaves the forge and its runner backend.
#[must_use]
pub fn registry_grant(attempt_id: &str, lease_token: &str) -> String {
    format!(
        "{GRANT_PREFIX}{attempt_id}_{}",
        grant_secret(attempt_id, lease_token)
    )
}

/// The secret part of [`registry_grant`].
#[must_use]
pub fn grant_secret(attempt_id: &str, lease_token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"tartan-ci-registry-grant\0");
    hasher.update(attempt_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(lease_token.as_bytes());
    hex::encode(hasher.finalize())
}

/// The bearer secret a runner presents to `POST /-/ci/attempts/<attempt>/result` when it
/// pushes its result. Derived from the attempt's lease token under its own domain, so it
/// cannot be used as a registry grant and the lease token itself never leaves the forge.
#[must_use]
pub fn result_secret(attempt_id: &str, lease_token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"tartan-ci-runner-result\0");
    hasher.update(attempt_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(lease_token.as_bytes());
    hex::encode(hasher.finalize())
}

/// The bearer secret an attempt's workload presents to `POST /-/ci/attempts/<attempt>/identity`
/// for a signed identity token. `cuenv ci` holds this one, so it is good for nothing else.
#[must_use]
pub fn identity_secret(attempt_id: &str, lease_token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"tartan-ci-job-identity\0");
    hasher.update(attempt_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(lease_token.as_bytes());
    hex::encode(hasher.finalize())
}

/// Splits a presented grant into its attempt id and secret, or `None` when it is not one.
#[must_use]
pub fn parse_grant(secret: &str) -> Option<(&str, &str)> {
    let rest = secret.strip_prefix(GRANT_PREFIX)?;
    let (attempt_id, hex) = rest.rsplit_once('_')?;
    let attempt_ok = attempt_id.starts_with("att_")
        && attempt_id.len() <= 64
        && attempt_id[4..]
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    let hex_ok = hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    (attempt_ok && attempt_id.len() > 4 && hex_ok).then_some((attempt_id, hex))
}

/// Whether image `name` (relative to the repository's path) is under the attempt's quarantine
/// name.
#[must_use]
pub fn grant_covers(attempt_id: &str, name: &str) -> bool {
    let quarantine = quarantine_name(attempt_id);
    name == quarantine
        || name
            .strip_prefix(quarantine.as_str())
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Whether image `name` is a CI quarantine name, which only a grant may push to.
#[must_use]
pub fn is_quarantine(name: &str) -> bool {
    name == "ci" || name.starts_with("ci/")
}

/// The name an image pushed as `name` under the attempt's quarantine is promoted to: the rest
/// after `ci/<attempt_id>`, `""` being the repository's own image.
#[must_use]
pub fn promoted_name(attempt_id: &str, name: &str) -> Option<String> {
    let quarantine = quarantine_name(attempt_id);
    let rest = name.strip_prefix(quarantine.as_str())?;
    if rest.is_empty() {
        Some(String::new())
    } else {
        rest.strip_prefix('/').map(str::to_owned)
    }
}

/// The registry host and the attempt's quarantine image prefix, from the repository's HTTPS clone
/// URL (`https://<host>/<path>.git`, as the forge forms it): `(<host>, <host>/<path>/ci/<attempt>)`.
/// `None` for any other URL, such as a forge without a public HTTPS address.
#[must_use]
pub fn quarantine_prefix(clone_url: &str, attempt_id: &str) -> Option<(String, String)> {
    let rest = clone_url.strip_prefix("https://")?;
    let (host, path) = rest.split_once('/')?;
    let path = path.strip_suffix(".git")?;
    let host_ok = !host.is_empty() && !host.contains('@') && !host.contains('?');
    let path_ok = !path.is_empty()
        && !path.contains("//")
        && path
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..");
    (host_ok && path_ok).then(|| {
        let prefix = format!("{host}/{path}/{}", quarantine_name(attempt_id));
        (host.to_owned(), prefix)
    })
}

/// Constant-time comparison of two grant secrets.
#[must_use]
pub fn secrets_match(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0_u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    const ATTEMPT: &str = "att_01jfz8k2n3p4q5r6s7t8v9w0xy";

    #[test]
    fn grants_round_trip_and_depend_on_the_lease() {
        let grant = registry_grant(ATTEMPT, "lease_a");
        let (attempt, secret) = parse_grant(&grant).expect("a grant");
        assert_eq!(attempt, ATTEMPT);
        assert!(secrets_match(secret, &grant_secret(ATTEMPT, "lease_a")));
        assert!(!secrets_match(secret, &grant_secret(ATTEMPT, "lease_b")));
        assert_ne!(
            grant_secret(ATTEMPT, "lease_a"),
            grant_secret("att_other", "lease_a")
        );
    }

    #[test]
    fn result_secrets_are_distinct_from_grants_and_bound_to_the_lease() {
        let secret = result_secret("att_1", "lease_1");
        assert_eq!(secret.len(), 64);
        assert_eq!(secret, result_secret("att_1", "lease_1"));
        assert_ne!(secret, result_secret("att_1", "lease_2"));
        assert_ne!(secret, result_secret("att_2", "lease_1"));
        assert!(!grant_secret("att_1", "lease_1").contains(&secret));
    }

    #[test]
    fn other_credentials_are_not_grants() {
        assert_eq!(parse_grant("tartan_pat_abc"), None);
        assert_eq!(parse_grant("tartan_ci_att__"), None);
        assert_eq!(
            parse_grant(&format!("tartan_ci_att_X_{}", "a".repeat(64))),
            None
        );
        assert_eq!(
            parse_grant(&format!("tartan_ci_{ATTEMPT}_{}", "A".repeat(64))),
            None
        );
        assert_eq!(
            parse_grant(&format!("tartan_ci_{ATTEMPT}_{}", "a".repeat(63))),
            None
        );
    }

    #[test]
    fn a_grant_covers_only_its_quarantine() {
        assert!(grant_covers(ATTEMPT, &format!("ci/{ATTEMPT}")));
        assert!(grant_covers(ATTEMPT, &format!("ci/{ATTEMPT}/tartan")));
        assert!(!grant_covers(ATTEMPT, &format!("ci/{ATTEMPT}x/tartan")));
        assert!(!grant_covers(ATTEMPT, "tartan"));
        assert!(!grant_covers(ATTEMPT, ""));
        assert!(is_quarantine("ci/anything"));
        assert!(!is_quarantine("cid"));
    }

    #[test]
    fn quarantine_prefix_comes_from_the_clone_url() {
        assert_eq!(
            quarantine_prefix("https://code.example.com/acme/api.git", ATTEMPT),
            Some((
                "code.example.com".to_owned(),
                format!("code.example.com/acme/api/ci/{ATTEMPT}")
            ))
        );
        assert_eq!(
            quarantine_prefix("http://code.example.com/acme/api.git", ATTEMPT),
            None
        );
        assert_eq!(quarantine_prefix("/repo_id.git", ATTEMPT), None);
        assert_eq!(quarantine_prefix("https://u@h/acme/api.git", ATTEMPT), None);
        assert_eq!(
            quarantine_prefix("https://h/acme/../api.git", ATTEMPT),
            None
        );
    }

    #[test]
    fn promotion_drops_the_quarantine_prefix() {
        assert_eq!(
            promoted_name(ATTEMPT, &format!("ci/{ATTEMPT}/tartan")).as_deref(),
            Some("tartan")
        );
        assert_eq!(
            promoted_name(ATTEMPT, &format!("ci/{ATTEMPT}")).as_deref(),
            Some("")
        );
        assert_eq!(promoted_name(ATTEMPT, &format!("ci/{ATTEMPT}x")), None);
    }
}
