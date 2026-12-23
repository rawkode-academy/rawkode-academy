//! SSH remotes that extensions have the forge push a repository to.

use std::sync::LazyLock;

use regex::Regex;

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

/// Whether `url` is an SSH remote the forge may push to.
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn remotes_are_ssh_and_never_options() {
        for url in [
            "git@github.com:acme/web.git",
            "ssh://git@git.internal:2222/srv/web.git",
        ] {
            assert!(valid_url(url), "{url}");
        }
        for url in [
            "https://github.com/a/b.git",
            "git@github.com:-oProxyCommand=x",
            "-oProxyCommand=x@github.com:a/b",
            "ssh://git@github.com/a/../b",
        ] {
            assert!(!valid_url(url), "{url}");
        }
    }
}
