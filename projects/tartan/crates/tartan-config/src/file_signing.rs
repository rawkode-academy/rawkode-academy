//! Operator-controlled keys for signing extension files. Repository configuration cannot
//! select a key, override a service endpoint or supply credentials.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;
use serde_json::Value;

use crate::ci_deployment::{parse_oidc_provider, refuse_secret_fields, required_field};
use crate::deployment::{DeploymentError, OidcTokenProviderConfig};
use crate::secret_backends::{GoogleFederation, parse_google_federation};

/// Workload and immutable key bindings for Google Cloud KMS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SigningConfig {
    /// How the gateway obtains its subject token.
    pub identity: OidcTokenProviderConfig,
    /// How the gateway exchanges it for a scoped Google access token.
    pub google: GoogleFederation,
    /// Only these installation IDs may sign.
    pub installations: BTreeMap<String, SigningKey>,
}

/// Validated operator binding. The name survives a repository move.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SigningKey {
    name: String,
    version: String,
}

impl SigningKey {
    /// The stable client-facing key name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The exact KMS key version, relative to the Google KMS API root.
    pub fn version(&self) -> &str {
        &self.version
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    name: String,
    version: String,
}

// Resource names are interpolated into a fixed API URL. Permit only path components from
// the KMS resource grammar and require an explicit, positive version number.
static VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"^projects/[a-z0-9][a-z0-9-]{0,62}/locations/[a-z0-9-]{1,63}/keyRings/[a-zA-Z0-9_-]{1,63}/cryptoKeys/[a-zA-Z0-9_-]{1,63}/cryptoKeyVersions/[1-9][0-9]{0,18}$"
).expect("KMS resource pattern")
});
static INSTALLATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-7][0-9a-hjkmnp-tv-z]{25}$").expect("lowercase ULID pattern"));

pub(crate) fn parse_signing(value: Value) -> Result<SigningConfig, DeploymentError> {
    let invalid = |message: &str| DeploymentError::Invalid(format!("file_signing: {message}"));
    let Value::Object(mut fields) = value else {
        return Err(invalid("expected a struct"));
    };
    refuse_secret_fields("file_signing", &fields)?;
    if fields.remove("kind").as_ref().and_then(Value::as_str) != Some("gcp-kms") {
        return Err(invalid("kind must be gcp-kms"));
    }
    let identity = parse_oidc_provider(
        "file_signing.identity",
        required_field(&mut fields, "file_signing", "identity")?,
    )?;
    let google = parse_google_federation("file_signing", &mut fields)?;
    let Value::Object(bindings) = required_field(&mut fields, "file_signing", "installations")?
    else {
        return Err(invalid(
            "installations must be a struct keyed by installation ID",
        ));
    };
    if let Some(key) = fields.keys().next() {
        return Err(invalid(&format!("unknown setting {key}")));
    }
    if bindings.is_empty() {
        return Err(invalid("configure at least one installation"));
    }
    let mut installations = BTreeMap::new();
    let mut keys = BTreeSet::new();
    let mut names = BTreeSet::new();
    for (id, value) in bindings {
        if !INSTALLATION.is_match(&id) {
            return Err(invalid("expected a lowercase installation ID"));
        }
        let Binding { name, version } = serde_json::from_value(value).map_err(|_| {
            invalid(&format!(
                "installations.{id} must contain only name and version"
            ))
        })?;
        if !VERSION.is_match(&version) {
            return Err(invalid(&format!(
                "installations.{id} needs a full KMS key version"
            )));
        }
        if name.is_empty()
            || name.len() > 255
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_./+".contains(&b))
        {
            return Err(invalid(&format!("invalid key name for {id}")));
        }
        let key = version.rsplit_once('/').expect("validated version").0;
        if !keys.insert(key.to_owned()) || !names.insert(name.clone()) {
            return Err(invalid("each installation needs its own key and name"));
        }
        installations.insert(id, SigningKey { name, version });
    }
    Ok(SigningConfig {
        identity,
        google,
        installations,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "01m9grwzpabn2ftstev9z0j6w4";
    const VERSION_NAME: &str =
        "projects/example/locations/global/keyRings/tartan/cryptoKeys/cache/cryptoKeyVersions/2";

    fn example() -> Value {
        json!({
            "kind": "gcp-kms",
            "identity": {"kind": "file", "path": "/var/run/tartan/token"},
            "workload_identity_provider": "//iam.googleapis.com/projects/12345/locations/global/workloadIdentityPools/tartan/providers/forge",
            "installations": { (ID): { "name": "code.example/acme/api-1", "version": VERSION_NAME } },
        })
    }

    #[test]
    fn pins_an_installation_to_a_concrete_version() {
        let config = parse_signing(example()).expect("cloud signer");
        assert_eq!(config.installations[ID].version(), VERSION_NAME);
        assert_eq!(
            config.google.audience,
            format!("https:{}", config.google.workload_identity_provider)
        );
    }

    #[test]
    fn rejects_endpoint_overrides_credentials_and_ambiguous_names() {
        for field in ["endpoint", "private_key", "access_token", "key"] {
            let mut value = example();
            value[field] = json!("unsupported");
            assert!(parse_signing(value).is_err(), "{field}");
        }
        for (field, text) in [
            ("name", "invalid:signature"),
            ("name", "two\nlines"),
            ("name", ""),
            ("version", "../other"),
            ("version", "https://elsewhere"),
            ("extra", "field"),
        ] {
            let mut value = example();
            value["installations"][ID][field] = json!(text);
            assert!(parse_signing(value).is_err(), "{field} {text}");
        }
        for end in ["latest", "1?alt=json", "0", "3/other", "2%2fother"] {
            let mut value = example();
            value["installations"][ID]["version"] =
                json!(format!("{}{end}", VERSION_NAME.trim_end_matches('2')));
            assert!(parse_signing(value).is_err(), "{end}");
        }
    }

    #[test]
    fn no_two_installations_share_a_name_or_cloud_key() {
        for (name, version) in [
            ("other", VERSION_NAME.replace("/2", "/3")),
            (
                "code.example/acme/api-1",
                VERSION_NAME.replace("/cache/", "/other/"),
            ),
        ] {
            let mut value = example();
            value["installations"]["01m9grwzpabn2ftstev9z0j6w5"] =
                json!({ "name": name, "version": version });
            assert!(parse_signing(value).is_err());
        }
    }
}
