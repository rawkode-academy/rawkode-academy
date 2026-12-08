//! What the Android autofill service needs: the logins this device can
//! read, without their secrets, and which of them fit the app or web page
//! asking.
//!
//! Matching decides which credentials an app is offered, so it is strict:
//! a web page matches a login whose `url` has the same host, or a host the
//! page's host is a subdomain of (ignoring a leading `www.`); an app matches
//! only a login whose `url` names it as `androidapp://<package>`. A package
//! name is never mapped to a website, because any app can pick any package
//! name.

use dern_core::item::ItemType;
use dern_core::ports::TrustStore as _;
use futures_util::future::join_all;

use crate::{DernClient, Result};

/// The field that holds a login's address.
const URL_FIELD: &str = "url";
/// Fields that can hold a login's user name, in order of preference.
const USERNAME_FIELDS: [&str; 3] = ["username", "email", "user"];
/// The scheme that names an Android app in a `url` field.
const APP_SCHEME: &str = "androidapp://";

/// A login, without its secrets.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LoginEntry {
    /// The vault it is read through (`at:space/...`): for a shared item,
    /// the vault holding its link.
    pub vault: String,
    /// That vault's name.
    pub vault_name: String,
    /// The item's name in that vault.
    pub name: String,
    /// Its user name, if it has one.
    pub username: Option<String>,
    /// Its `url`, if it has one.
    pub url: Option<String>,
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// Every item with a `password` field that this device can read, as
    /// entries without secrets. Shared items are read through their link.
    /// Vaults that fail to verify are left out.
    pub async fn logins(&self) -> Result<Vec<LoginEntry>> {
        let engine = self.engine().await?;
        // Vaults as this device last saw them: autofill must not wait on
        // the network. A fresh install has nothing cached and syncs.
        let mut vaults = engine.trust().known_vaults().await?;
        if vaults.is_empty() {
            vaults = engine.list_vaults().await?;
        }
        let views = join_all(vaults.iter().map(|v| engine.read_vault(v))).await;
        let mut out = Vec::new();
        for (vault, view) in vaults.iter().zip(views) {
            let Ok(view) = view else {
                continue;
            };
            for (name, item) in view.items() {
                let fields = if item.plaintext.kind.as_str() == ItemType::LINK {
                    match engine.read_item(vault, name).await {
                        Ok(resolved) => resolved.plaintext.fields,
                        Err(_) => continue,
                    }
                } else {
                    item.plaintext.fields.clone()
                };
                if !fields.contains_key("password") {
                    continue;
                }
                out.push(LoginEntry {
                    vault: vault.to_string(),
                    vault_name: view.name.clone(),
                    name: name.to_owned(),
                    username: USERNAME_FIELDS.iter().find_map(|k| fields.get(*k)).cloned(),
                    url: fields.get(URL_FIELD).cloned(),
                });
            }
        }
        Ok(out)
    }

    /// Vaults this account can write to, for saving a new login.
    pub async fn writable_vaults(&self) -> Result<Vec<crate::VaultSummary>> {
        Ok(self
            .vaults()
            .await?
            .into_iter()
            .filter(|v| v.role == "owner" || v.role == "writer")
            .collect())
    }
}

/// The logins in `entries` that fit a web page on `web_domain`, or else the
/// app `app_package`. A browser passes both: the page's domain wins.
#[uniffi::export]
#[must_use]
#[allow(clippy::needless_pass_by_value)] // UniFFI passes arguments by value.
pub fn autofill_matches(
    entries: Vec<LoginEntry>,
    web_domain: Option<String>,
    app_package: Option<String>,
) -> Vec<LoginEntry> {
    let target = match (web_domain.as_deref().and_then(page_host), app_package) {
        (Some(host), _) => Target::Web(host),
        (None, Some(package)) if !package.is_empty() => Target::App(package),
        _ => return Vec::new(),
    };
    let mut out: Vec<LoginEntry> = entries
        .into_iter()
        .filter(|e| e.url.as_deref().is_some_and(|url| target.accepts(url)))
        .collect();
    out.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| a.vault_name.cmp(&b.vault_name))
    });
    out
}

/// A suggested item name and `url` for saving a login from `web_domain` or
/// `app_package`.
#[uniffi::export]
#[must_use]
#[allow(clippy::needless_pass_by_value)] // UniFFI passes arguments by value.
pub fn autofill_save_target(web_domain: Option<String>, app_package: Option<String>) -> SaveTarget {
    if let Some(host) = web_domain.as_deref().and_then(page_host) {
        return SaveTarget {
            name: host.clone(),
            url: format!("https://{host}"),
        };
    }
    let package = app_package.unwrap_or_default();
    SaveTarget {
        name: package.clone(),
        url: format!("{APP_SCHEME}{package}"),
    }
}

/// Where a new login is saved from.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SaveTarget {
    /// A name for the item.
    pub name: String,
    /// Its `url`.
    pub url: String,
}

enum Target {
    Web(String),
    App(String),
}

impl Target {
    fn accepts(&self, url: &str) -> bool {
        match self {
            Self::Web(page) => saved_host(url).is_some_and(|saved| host_fits(page, &saved)),
            Self::App(package) => url
                .trim()
                .strip_prefix(APP_SCHEME)
                .is_some_and(|p| p.trim_end_matches('/') == package),
        }
    }
}

/// The host of a page's domain as Android reports it, normalised.
fn page_host(domain: &str) -> Option<String> {
    let domain = domain.trim();
    if domain.is_empty() {
        return None;
    }
    let with_scheme = if domain.contains("://") {
        domain.to_owned()
    } else {
        format!("https://{domain}")
    };
    host_of(&with_scheme)
}

/// The host of a saved `http` or `https` URL, normalised.
fn saved_host(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    host_of(parsed.as_str())
}

fn host_of(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed
        .host_str()?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_owned();
    (!host.is_empty()).then_some(host)
}

/// A page on `page` may use a login saved for `saved`: the same host, or a
/// subdomain of it. A bare top-level name (no dot) never matches by suffix.
fn host_fits(page: &str, saved: &str) -> bool {
    page == saved
        || (saved.contains('.')
            && page
                .strip_suffix(saved)
                .is_some_and(|prefix| prefix.ends_with('.')))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, url: &str) -> LoginEntry {
        LoginEntry {
            vault: "at:space/did:plc:a/x/y".into(),
            vault_name: "Personal".into(),
            name: name.into(),
            username: Some("me".into()),
            url: Some(url.into()),
        }
    }

    fn names(found: &[LoginEntry]) -> Vec<String> {
        found.iter().map(|e| e.name.clone()).collect()
    }

    fn all() -> Vec<LoginEntry> {
        vec![
            entry("github", "https://github.com/login"),
            entry("google", "https://accounts.google.com"),
            entry("evil", "https://github.com.evil.example"),
            entry("plain", "http://example.org"),
            entry("app", "androidapp://com.example.bank"),
            entry("ftp", "ftp://github.com"),
            entry("tld", "https://com"),
        ]
    }

    #[test]
    fn pages_match_their_host_and_subdomains() {
        let m = |d: &str| names(&autofill_matches(all(), Some(d.into()), None)).join(",");
        assert_eq!(m("github.com"), "github");
        assert_eq!(m("www.github.com"), "github");
        assert_eq!(m("gist.github.com"), "github");
        assert_eq!(m("GITHUB.COM."), "github");
        assert_eq!(m("https://github.com/x"), "github");
        assert_eq!(m("example.org"), "plain");
    }

    #[test]
    fn lookalike_and_parent_domains_do_not_match() {
        let m = |d: &str| names(&autofill_matches(all(), Some(d.into()), None));
        assert_eq!(m("notgithub.com"), Vec::<String>::new());
        assert_eq!(m("github.com.evil.example"), ["evil"]);
        assert!(
            m("google.com").is_empty(),
            "a parent domain is not offered a subdomain's login"
        );
        assert_eq!(m("evil.example"), Vec::<String>::new());
        assert!(
            m("example.com").is_empty(),
            "a bare TLD never matches by suffix"
        );
    }

    #[test]
    fn apps_match_only_their_own_package() {
        let m = |p: &str| names(&autofill_matches(all(), None, Some(p.into())));
        assert_eq!(m("com.example.bank"), ["app"]);
        assert_eq!(m("com.example"), Vec::<String>::new());
        assert!(
            m("com.github.android").is_empty(),
            "packages are never mapped to websites"
        );
    }

    #[test]
    fn a_browser_page_wins_over_the_browser_package() {
        let found = autofill_matches(
            all(),
            Some("github.com".into()),
            Some("com.example.bank".into()),
        );
        assert_eq!(names(&found), ["github"]);
    }

    #[test]
    fn nothing_matches_without_a_target() {
        assert_eq!(
            autofill_matches(all(), None, None),
            Vec::<LoginEntry>::new()
        );
        assert_eq!(
            autofill_matches(all(), Some(" ".into()), Some(String::new())),
            Vec::<LoginEntry>::new()
        );
    }

    #[test]
    fn save_targets() {
        assert_eq!(
            autofill_save_target(
                Some("www.GitHub.com".into()),
                Some("com.android.chrome".into())
            ),
            SaveTarget {
                name: "github.com".into(),
                url: "https://github.com".into()
            }
        );
        assert_eq!(
            autofill_save_target(None, Some("com.example.bank".into())).url,
            "androidapp://com.example.bank"
        );
    }
}
