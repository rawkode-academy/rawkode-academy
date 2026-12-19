//! Push mirrors: the Git hosts a repository's branches and tags are copied to.
//!
//! ```cue
//! package tartan
//!
//! mirrors: github: url: "git@github.com:rawkode-academy/rawkode-academy.git"
//! ```
//!
//! Each entry of `mirrors` is named, and has:
//!
//! - `url`: the mirror's SSH remote, `git@host:path` or `ssh://user@host[:port]/path`. The forge
//!   makes a key for each mirror and shows its public half; the mirror's admins add it to the
//!   remote as a deploy key with write access. No token or secret is ever configured.
//! - `force` (default `false`): when `true`, the mirror's branches and tags are overwritten
//!   with the repository's. When `false`, a branch only moves forward, or from the commit the
//!   repository last had, so a commit pushed to the mirror directly is never lost; such a branch
//!   is reported as diverged instead.
//! - `prune` (default `false`): when `true`, branches and tags the repository does not have are
//!   deleted from the mirror. When `false`, only those deleted in the repository while the
//!   forge mirrors it are.
//! - `pull` (optional): an `https://` Git remote, usually the same repository as `url`, whose
//!   `main` the forge fast-forwards the repository's `main` to, about every minute. It is read
//!   without credentials, so it must be public. `main` only ever moves forward: when the two have
//!   diverged nothing is changed.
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
    /// The Git remote's SSH URL.
    pub url: String,
    /// Overwrite the mirror's branches and tags.
    #[serde(default)]
    pub force: bool,
    /// Delete branches and tags the repository does not have.
    #[serde(default)]
    pub prune: bool,
    /// A public `https://` remote whose `main` the repository's `main` follows (fast-forward only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull: Option<String>,
}

static NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9-]{0,31}$").expect("valid regex"));

// `user@host:path` (scp-like) or `ssh://[user@]host[:port]/path`. Hosts are DNS names or IPv4,
// users and paths a conservative character set, so nothing reaches ssh as an option.
static SCP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^[A-Za-z0-9_][A-Za-z0-9._-]{0,63}@[A-Za-z0-9][A-Za-z0-9.-]{0,252}:[A-Za-z0-9_~][A-Za-z0-9._/~-]{0,1023}$",
    )
    .expect("valid regex")
});
static SSH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^ssh://([A-Za-z0-9_][A-Za-z0-9._-]{0,63}@)?[A-Za-z0-9][A-Za-z0-9.-]{0,252}(:[0-9]{1,5})?/[A-Za-z0-9._/~-]{1,1024}$",
    )
    .expect("valid regex")
});

/// Whether `name` can name a mirror: lower case letters, digits and `-`, starting with a
/// letter, at most 32 characters.
pub fn valid_name(name: &str) -> bool {
    NAME.is_match(name)
}

// `https://host[:port]/path`, with no credentials, query or fragment.
static HTTPS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^https://[A-Za-z0-9][A-Za-z0-9.-]{0,252}(:[0-9]{1,5})?/[A-Za-z0-9._/~-]{1,1024}$")
        .expect("valid regex")
});

/// Whether `url` is an `https://` remote a mirror may pull `main` from.
pub fn valid_pull_url(url: &str) -> bool {
    !url.contains("..") && HTTPS.is_match(url)
}

/// Whether `url` is an SSH remote a mirror may push to.
pub fn valid_url(url: &str) -> bool {
    !url.contains("..") && (SCP.is_match(url) || SSH.is_match(url))
}

/// The host of a valid SSH remote `url`, as `known_hosts` names it: `host`, or `[host]:port`
/// for a port other than 22.
pub fn known_hosts_name(url: &str) -> Option<String> {
    if let Some(rest) = url.strip_prefix("ssh://") {
        let authority = rest.split('/').next()?;
        let host_port = authority.rsplit('@').next()?;
        return Some(match host_port.split_once(':') {
            None => host_port.to_owned(),
            Some((host, "22")) => host.to_owned(),
            Some((host, port)) => format!("[{host}]:{port}"),
        });
    }
    let (_, rest) = url.split_once('@')?;
    Some(rest.split(':').next()?.to_owned())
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
                    "mirrors.{name}.url {url:?} is not an SSH remote such as \"git@github.com:acme/web.git\": the forge pushes with a deploy key it makes"
                ));
            }
            Some(other) => return invalid(format!("mirrors.{name}.url is {other}, not a string")),
            None => return invalid(format!("mirrors.{name} has no url")),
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
        let pull = match entry.remove("pull") {
            None => None,
            Some(Value::String(pull)) if valid_pull_url(&pull) => Some(pull),
            Some(Value::String(pull)) => {
                return invalid(format!(
                    "mirrors.{name}.pull {pull:?} is not an https remote such as \"https://github.com/acme/web.git\""
                ));
            }
            Some(other) => return invalid(format!("mirrors.{name}.pull is {other}, not a string")),
        };
        if let Some(key) = entry.keys().next() {
            return invalid(format!(
                "mirrors.{name} has {key:?}: a mirror has url, force, prune and pull"
            ));
        }
        mirrors.insert(
            name,
            Mirror {
                url,
                force,
                prune,
                pull,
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
            "github": {"url": "git@github.com:acme/web.git"},
            "backup": {"url": "ssh://git@git.internal:2222/srv/web.git", "force": true, "prune": true},
        }))
        .expect("valid");
        assert_eq!(
            mirrors["github"],
            Mirror {
                url: "git@github.com:acme/web.git".into(),
                force: false,
                prune: false,
                pull: None,
            }
        );
        assert!(mirrors["backup"].force && mirrors["backup"].prune);
    }

    #[test]
    fn reads_and_checks_pull_remotes() {
        let mirrors = check(json!({
            "github": {"url": "git@github.com:acme/web.git", "pull": "https://github.com/acme/web.git"},
        }))
        .expect("valid");
        assert_eq!(
            mirrors["github"].pull.as_deref(),
            Some("https://github.com/acme/web.git")
        );
        for pull in [
            "http://github.com/acme/web.git",
            "https://token@github.com/acme/web.git",
            "https://github.com/acme/web.git?x=1",
            "https://github.com/acme/../web.git",
            "git@github.com:acme/web.git",
        ] {
            let error =
                check(json!({"github": {"url": "git@github.com:acme/web.git", "pull": pull}}))
                    .expect_err(pull)
                    .to_string();
            assert!(error.contains("not an https remote"), "{pull}: {error}");
        }
    }

    #[test]
    fn names_hosts_as_known_hosts_does() {
        for (url, host) in [
            ("git@github.com:acme/web.git", "github.com"),
            ("ssh://git@github.com/acme/web.git", "github.com"),
            ("ssh://git@github.com:22/acme/web.git", "github.com"),
            (
                "ssh://git@git.internal:2222/srv/web.git",
                "[git.internal]:2222",
            ),
            ("ssh://localhost/tmp/web.git", "localhost"),
        ] {
            assert_eq!(known_hosts_name(url).as_deref(), Some(host), "{url}");
        }
    }

    #[test]
    fn refuses_invalid_mirrors() {
        for (value, expected) in [
            (json!([]), "not a struct"),
            (
                json!({"GitHub": {"url": "git@github.com:a/b"}}),
                "not a mirror name",
            ),
            (json!({"github": {}}), "has no url"),
            (
                json!({"github": {"url": "https://github.com/a/b.git"}}),
                "not an SSH remote",
            ),
            (
                json!({"github": {"url": "git@github.com:-oProxyCommand=x"}}),
                "not an SSH remote",
            ),
            (
                json!({"github": {"url": "-oProxyCommand=x@github.com:a/b"}}),
                "not an SSH remote",
            ),
            (
                json!({"github": {"url": "ssh://git@github.com/a/../b"}}),
                "not an SSH remote",
            ),
            (
                json!({"github": {"url": "git@github.com:a/b", "force": "yes"}}),
                "not a boolean",
            ),
            (
                json!({"github": {"url": "git@github.com:a/b", "credential": "x"}}),
                "has \"credential\"",
            ),
        ] {
            let error = check(value.clone()).expect_err("refused").to_string();
            assert!(error.contains(expected), "{value}: {error}");
        }
    }
}
