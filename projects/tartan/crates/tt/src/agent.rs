//! A tightly scoped forge client for event consumers.
//! The model never selects a forge, credential, repository or project.

use anyhow::{Context as _, Result, bail, ensure};
use reqwest::Method;
use serde::Deserialize;
use serde_json::Value;

use crate::cli::{EventsArgs, Target};
use crate::config::Config;
use crate::ctx::Ctx;
use crate::forge::{self, Forge, ForgeCredential};

const RESPONSE_LIMIT: usize = 4 * 1024 * 1024;

/// Identifiers usable as a single literal URL path segment.
pub(crate) fn segment(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 255
        && !matches!(text, "." | "..")
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

pub(crate) fn validate(repo: &str, project: Option<&str>) -> Result<()> {
    ensure!(
        repo.len() <= 1024
            && repo.split('/').all(|s| {
                (1..=64).contains(&s.len())
                    && !s.starts_with('-')
                    && !s.ends_with('-')
                    && s.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            }),
        "invalid repository path"
    );
    if let Some(name) = project {
        ensure!(
            segment(name)
                && name.len() <= 100
                && name.as_bytes()[0].is_ascii_alphanumeric()
                && !name.bytes().any(|b| b.is_ascii_uppercase()),
            "invalid project name"
        );
    }
    Ok(())
}

/// A single repository and, optionally, one of its projects.
pub(crate) struct Scope {
    client: Forge,
    repo: String,
    project: Option<String>,
}

/// Replay cursor parameters.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Page {
    pub extension: Option<String>,
    pub source: Option<String>,
    pub after: Option<u64>,
    pub limit: Option<u32>,
    #[serde(default)]
    pub latest: bool,
}

impl Scope {
    pub(crate) fn open(ctx: &Ctx, target: Target) -> Result<Self> {
        validate(&target.repo, target.project.as_deref())?;
        let config = Config::load(&ctx.dirs.config)?;
        let origin = forge::choose(ctx, target.forge.as_deref(), &config)?
            .context("select a forge with --forge or TT_FORGE")?;
        let credential = if let Some(key) = target.token_env {
            let secret = std::env::var(&key).context("token variable is unset")?;
            ensure!(
                secret.starts_with(tartan_identity_api::TOKEN_PREFIX)
                    && secret
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
                "expected a Tartan access token in the selected environment variable"
            );
            Some(ForgeCredential {
                kind: "token".to_owned(),
                secret,
            })
        } else {
            None
        };
        Ok(Self {
            client: Forge::with_credential(&origin, credential)?,
            repo: target.repo,
            project: target.project,
        })
    }

    pub(crate) fn project_scoped(&self) -> bool {
        self.project.is_some()
    }

    fn path(&self, resource: &str, scoped: bool) -> String {
        let root = format!("/-/api/tree/{}/-", self.repo);
        if scoped && let Some(project) = &self.project {
            return format!("{root}/projects/{project}/{resource}");
        }
        format!("{root}/{resource}")
    }

    async fn get(&self, resource: &str, scoped: bool) -> Result<Value> {
        Ok(self
            .client
            .send_bounded(
                Method::GET,
                &self.path(resource, scoped),
                None,
                RESPONSE_LIMIT,
            )
            .await?)
    }

    pub(crate) async fn page(&self, page: Page) -> Result<Value> {
        let path = match page.extension {
            Some(id) if segment(&id) => format!("extensions/{id}/events"),
            Some(_) => bail!("invalid extension identifier"),
            None if self.project_scoped() => bail!("a project event feed requires an extension"),
            None => "events".to_owned(),
        };
        let n = page.limit.unwrap_or(30);
        ensure!((1..=100).contains(&n), "limit must be 1 to 100");
        let query = match (page.source, page.after, page.latest) {
            (Some(source), Some(after), false) => {
                ensure!(
                    source.split_once(':').is_some_and(|(kind, id)| {
                        matches!(kind, "repo" | "extension") && segment(id)
                    }) && after <= i64::MAX as u64,
                    "invalid event cursor"
                );
                format!("source={source}&after={after}")
            }
            (None, None, latest) => format!("latest={latest}"),
            _ => bail!("pass source and after together, or use latest"),
        };
        self.get(&format!("{path}?{query}&n={n}"), true).await
    }
}

/// Read one forward page, sending only its JSON to stdout.
pub async fn events(ctx: &Ctx, args: EventsArgs) -> Result<i32> {
    let scope = Scope::open(ctx, args.target)?;
    let page = scope
        .page(Page {
            extension: args.extension,
            source: args.source,
            after: args.after,
            limit: Some(args.limit),
            latest: args.latest,
        })
        .await?;
    println!("{page}");
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_and_discovered_names_cannot_change_the_route() {
        assert!(validate("acme/platform", Some("rka-website")).is_ok());
        for path in [
            "",
            "/acme",
            "team//repo",
            "../private",
            "project/-/code",
            "repo?x=1",
            "a%2fb",
        ] {
            assert!(validate(path, None).is_err());
        }
        for name in [
            "", ".", "..", "x/y", r"a\b", "%2e%2e", "name?x", "#frag", "x&write",
        ] {
            assert!(!segment(name));
            assert!(validate("repo", Some(name)).is_err());
        }
    }
}
