//! Identity references: how configuration names a person before the forge has an account for
//! them (design `oidc-accounts` D2).
//!
//! | Reference | Names |
//! | --- | --- |
//! | `google:sub:1029384756` | the OpenID Connect subject `1029384756` at provider `google` |
//! | `google:email:ada@example.com` | whoever provider `google` asserts, as verified, has that email |
//! | `user:ada` | whoever first signed in as `ada` at the provider with `usernames: true` |
//! | `did:plc:…`, `did:web:…` | the ATProto identity with that DID, once an account links it |
//!
//! A provider id is `[a-z][a-z0-9-]{0,31}` and is never `did`. An email is compared
//! case-insensitively, so its canonical form is lower case. [`IdentityRef::canonical`] gives the
//! one spelling the forge compares; an account's own references are built in that same form.

use std::sync::LazyLock;

use regex::Regex;

use crate::did::Did;

static PROVIDER_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9-]{0,31}$").expect("valid regex"));

static USERNAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9._-]{0,62}$").expect("valid regex"));

/// `name` as the forge compares usernames, in lower case; `None` when it can't be one.
pub fn username(name: &str) -> Option<String> {
    let name = name.to_lowercase();
    USERNAME.is_match(&name).then_some(name)
}

/// The longest subject or email a reference may carry, in bytes.
const MAX_VALUE: usize = 255;

/// Whether `id` is a valid provider id.
pub fn is_provider_id(id: &str) -> bool {
    PROVIDER_ID.is_match(id) && id != "did"
}

/// A reference to a person's identity.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IdentityRef {
    /// An OpenID Connect subject at a configured provider.
    Subject {
        /// The provider's id in the deployment configuration.
        provider: String,
        /// The `sub` claim.
        subject: String,
    },
    /// A verified email asserted by a configured provider, in lower case.
    Email {
        /// The provider's id in the deployment configuration.
        provider: String,
        /// The address, lower case.
        email: String,
    },
    /// A username, in lower case. It belongs to the first account that signed in with it.
    Username(String),
    /// A linked ATProto identity.
    Did(Did),
}

impl IdentityRef {
    /// The reference for a subject.
    pub fn subject(provider: &str, subject: &str) -> String {
        format!("{provider}:sub:{subject}")
    }

    /// The reference for a verified email, in canonical (lower-case) form.
    pub fn email(provider: &str, email: &str) -> String {
        format!("{provider}:email:{}", email.to_lowercase())
    }

    /// The reference for a username in lower case.
    pub fn user(username: &str) -> String {
        format!("user:{username}")
    }

    /// The one spelling the forge compares.
    pub fn canonical(&self) -> String {
        match self {
            Self::Subject { provider, subject } => Self::subject(provider, subject),
            Self::Email { provider, email } => Self::email(provider, email),
            Self::Username(username) => Self::user(username),
            Self::Did(did) => did.as_str().to_owned(),
        }
    }

    /// The provider this reference needs, if any.
    pub fn provider(&self) -> Option<&str> {
        match self {
            Self::Subject { provider, .. } | Self::Email { provider, .. } => Some(provider),
            Self::Username(_) | Self::Did(_) => None,
        }
    }
}

impl std::fmt::Display for IdentityRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.canonical())
    }
}

impl std::str::FromStr for IdentityRef {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.starts_with("did:") {
            return text.parse().map(Self::Did);
        }
        let shape = || {
            format!(
                "{text:?} is not an identity reference: write <provider>:sub:<subject>, \
                 <provider>:email:<address>, user:<username> or a DID"
            )
        };
        let (provider, rest) = text.split_once(':').ok_or_else(shape)?;
        if provider == "user" && !rest.contains(':') {
            return username(rest)
                .map(Self::Username)
                .ok_or_else(|| format!("{text:?}: {rest:?} is not a username"));
        }
        let (kind, value) = rest.split_once(':').ok_or_else(shape)?;
        if !is_provider_id(provider) {
            return Err(format!(
                "{text:?}: {provider:?} is not a provider id (a-z first, then a-z, 0-9 and -, at most 32)"
            ));
        }
        if value.is_empty() || value.len() > MAX_VALUE || value.chars().any(char::is_control) {
            return Err(format!(
                "{text:?}: the {kind} is empty, longer than {MAX_VALUE} bytes or has control characters"
            ));
        }
        match kind {
            "sub" => Ok(Self::Subject {
                provider: provider.to_owned(),
                subject: value.to_owned(),
            }),
            "email" => {
                let at = value.find('@');
                if at.is_none_or(|at| at == 0 || at == value.len() - 1) || value.contains(' ') {
                    return Err(format!("{text:?}: {value:?} is not an email address"));
                }
                Ok(Self::Email {
                    provider: provider.to_owned(),
                    email: value.to_lowercase(),
                })
            }
            _ => Err(shape()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_each_kind() {
        assert_eq!(
            "google:sub:1029".parse(),
            Ok(IdentityRef::Subject {
                provider: "google".into(),
                subject: "1029".into()
            })
        );
        let email: IdentityRef = "okta-prod:email:Ada@Example.com".parse().expect("valid");
        assert_eq!(email.canonical(), "okta-prod:email:ada@example.com");
        assert_eq!(email.provider(), Some("okta-prod"));
        let did: IdentityRef = "did:plc:abcdefghijklmnopqrstuvwx".parse().expect("valid");
        assert_eq!(did.canonical(), "did:plc:abcdefghijklmnopqrstuvwx");
        assert_eq!(did.provider(), None);
        let user: IdentityRef = "user:Ada-L".parse().expect("valid");
        assert_eq!(user.canonical(), "user:ada-l");
        assert_eq!(user.provider(), None);
        // A provider may be called `user`.
        let subject: IdentityRef = "user:sub:1".parse().expect("valid");
        assert_eq!(subject.provider(), Some("user"));
        // A subject may itself hold colons.
        let urn: IdentityRef = "corp:sub:urn:corp:42".parse().expect("valid");
        assert_eq!(urn.canonical(), "corp:sub:urn:corp:42");
    }

    #[test]
    fn refuses_malformed_references() {
        for bad in [
            "ada@example.com",
            "google:1029",
            "google:name:ada",
            "Google:sub:1",
            "did:sub:1",
            "google:sub:",
            "user:",
            "user:-ada",
            "user:a da",
            "google:email:ada",
            "google:email:@example.com",
            "did:plc:short",
            "1google:sub:1",
        ] {
            assert!(bad.parse::<IdentityRef>().is_err(), "{bad} is refused");
        }
        assert!(
            format!("google:sub:{}", "x".repeat(256))
                .parse::<IdentityRef>()
                .is_err()
        );
    }

    #[test]
    fn provider_ids() {
        assert!(is_provider_id("google"));
        assert!(is_provider_id("a"));
        assert!(is_provider_id("dev-net2"));
        assert!(!is_provider_id("did"));
        assert!(!is_provider_id("2fa"));
        assert!(!is_provider_id(&"a".repeat(33)));
    }
}
