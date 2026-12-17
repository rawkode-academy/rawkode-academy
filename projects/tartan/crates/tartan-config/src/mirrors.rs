//! Push mirrors: the Git hosts a repository's branches and tags are copied to.
//!
//! ```cue
//! package tartan
//!
//! mirrors: github: url: "https://github.com/rawkode-academy/rawkode-academy.git"
//! ```
//!
//! Each entry of `mirrors` is named, and has:
//!
//! - `url`: the Git remote, an absolute `http(s)` URL with no credentials, query or fragment.
//! - `credential`: the deployment's push credential to use (its `mirrors.<id>` in the package
//!   `forge`); the entry's own name when left out. The deployment decides which URLs each
//!   credential may push to, so a repository can only name remotes its operator allowed.
//! - `force` (default `false`): when `true`, the mirror's branches and tags are overwritten
//!   with the repository's. When `false`, a branch only moves forward, or from the commit the
//!   repository last had, so a commit pushed to the mirror directly is never lost; such a branch
//!   is reported as diverged instead.
//! - `prune` (default `false`): when `true`, branches and tags the repository does not have are
//!   deleted from the mirror. When `false`, only those deleted in the repository while the
//!   forge mirrors it are.
//!
//! Only `refs/heads/*` and `refs/tags/*` are mirrored. A project's configuration has no
//! mirrors: they are the repository's.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ConfigError;

/// One push mirror.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mirror {
    /// The Git remote's URL.
    pub url: String,
    /// The deployment's credential to push with.
    pub credential: String,
    /// Overwrite the mirror's branches and tags.
    #[serde(default)]
    pub force: bool,
    /// Delete branches and tags the repository does not have.
    #[serde(default)]
    pub prune: bool,
}

static NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9-]{0,31}$").expect("valid regex"));

/// Whether `name` can name a mirror or a deployment's push credential: lower case letters,
/// digits and `-`, starting with a letter, at most 32 characters.
pub fn valid_name(name: &str) -> bool {
    NAME.is_match(name)
}

/// Whether `url` is a Git remote a mirror may push to: an absolute `http(s)` URL with a host
/// and no credentials, query, fragment or whitespace.
pub fn valid_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    if !matches!(scheme, "http" | "https") || url.len() > 2048 {
        return false;
    }
    let authority = rest.split('/').next().unwrap_or_default();
    !authority.is_empty()
        && !authority.contains('@')
        && !url.contains(['?', '#'])
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Checks the `mirrors` field.
pub(crate) fn check(value: Value) -> Result<BTreeMap<String, Mirror>, ConfigError> {
    let invalid = |message: String| Err(ConfigError::Invalid(message));
    let Value::Object(entries) = value else {
        return invalid("mirrors is not a struct".into());
    };
    let mut mirrors = BTreeMap::new();
    for (name, entry) in entries {
        if !valid_name(&name) {
            return invalid(format!(
                "mirrors: {name:?} is not a mirror name (lower case letters, digits and -)"
            ));
        }
        let Value::Object(mut entry) = entry else {
            return invalid(format!("mirrors.{name} is not a struct"));
        };
        let url = match entry.remove("url") {
            Some(Value::String(url)) if valid_url(&url) => url,
            Some(Value::String(url)) => {
                return invalid(format!(
                    "mirrors.{name}.url {url:?} is not an http(s) Git remote without credentials"
                ));
            }
            Some(other) => return invalid(format!("mirrors.{name}.url is {other}, not a string")),
            None => return invalid(format!("mirrors.{name} has no url")),
        };
        let credential = match entry.remove("credential") {
            None => name.clone(),
            Some(Value::String(credential)) if valid_name(&credential) => credential,
            Some(other) => {
                return invalid(format!(
                    "mirrors.{name}.credential is {other}, not a credential name"
                ));
            }
        };
        let mut flag = |key: &str| match entry.remove(key) {
            None => Ok(false),
            Some(Value::Bool(value)) => Ok(value),
            Some(other) => Err(ConfigError::Invalid(format!(
                "mirrors.{name}.{key} is {other}, not a boolean"
            ))),
        };
        let force = flag("force")?;
        let prune = flag("prune")?;
        if let Some(key) = entry.keys().next() {
            return invalid(format!(
                "mirrors.{name} has {key:?}: a mirror has url, credential, force and prune"
            ));
        }
        mirrors.insert(
            name,
            Mirror {
                url,
                credential,
                force,
                prune,
            },
        );
    }
    Ok(mirrors)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_mirrors_with_defaults() {
        let mirrors = check(json!({
            "github": {"url": "https://github.com/acme/web.git"},
            "backup": {"url": "http://git.internal/web", "credential": "internal", "force": true, "prune": true},
        }))
        .expect("valid");
        assert_eq!(
            mirrors["github"],
            Mirror {
                url: "https://github.com/acme/web.git".into(),
                credential: "github".into(),
                force: false,
                prune: false,
            }
        );
        assert_eq!(mirrors["backup"].credential, "internal");
        assert!(mirrors["backup"].force && mirrors["backup"].prune);
    }

    #[test]
    fn refuses_invalid_mirrors() {
        for (value, expected) in [
            (json!([]), "not a struct"),
            (
                json!({"GitHub": {"url": "https://github.com/a/b"}}),
                "not a mirror name",
            ),
            (json!({"github": {}}), "has no url"),
            (
                json!({"github": {"url": "git@github.com:a/b.git"}}),
                "not an http(s)",
            ),
            (
                json!({"github": {"url": "https://user:pw@github.com/a/b"}}),
                "without credentials",
            ),
            (
                json!({"github": {"url": "https://github.com/a/b?x=1"}}),
                "not an http(s)",
            ),
            (
                json!({"github": {"url": "file:///tmp/x"}}),
                "not an http(s)",
            ),
            (
                json!({"github": {"url": "https://github.com/a/b", "credential": "A B"}}),
                "not a credential name",
            ),
            (
                json!({"github": {"url": "https://github.com/a/b", "force": "yes"}}),
                "not a boolean",
            ),
            (
                json!({"github": {"url": "https://github.com/a/b", "branches": []}}),
                "has \"branches\"",
            ),
        ] {
            let error = check(value.clone()).expect_err("refused").to_string();
            assert!(error.contains(expected), "{value}: {error}");
        }
    }
}
