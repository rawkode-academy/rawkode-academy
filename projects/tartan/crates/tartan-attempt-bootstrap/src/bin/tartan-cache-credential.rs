//! Bazel credential helper for cuenv inside a Tartan job. Only the identity endpoint
//! receives the bootstrap secret. The client gets a short-lived, cache-scoped bearer.

use std::io::{Read, stdin, stdout};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, SecondsFormat};
use reqwest::Url;
use serde::Deserialize;
use serde_json::{Value, json};
use tartan_attempt_bootstrap::{ID_TOKEN_SECRET_ENV_VAR, ID_TOKEN_URL_ENV_VAR};

const MAX_REQUEST: u64 = 4096;
const MAX_REPLY: usize = 64 * 1024;

#[derive(Deserialize)]
struct Lookup {
    uri: String,
}

#[derive(Deserialize)]
struct Grant {
    token: String,
    expires_at_ms: i64,
}

fn endpoint(identity: &Url, uri: &str) -> Result<()> {
    let target = Url::parse(uri).context("expected a cache URL")?;
    ensure!(
        identity.scheme() == "https"
            && target.origin() == identity.origin()
            && target.username().is_empty()
            && target.password().is_none()
            && target.query().is_none()
            && target.fragment().is_none()
            && target.as_str() == uri,
        "expected a canonical HTTPS URL on the job's forge"
    );
    let path = target
        .path()
        .strip_prefix("/-/task-cache/")
        .context("expected a task cache endpoint")?;
    ensure!(
        path.contains('/')
            && path.split('/').all(|segment| {
                !segment.is_empty()
                    && segment
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            }),
        "expected a repository path"
    );
    Ok(())
}

fn credentials(grant: Grant) -> Result<Value> {
    let expires =
        DateTime::from_timestamp_millis(grant.expires_at_ms).context("invalid expiration")?;
    ensure!(
        !grant.token.is_empty() && grant.token.bytes().all(|b| b.is_ascii_graphic()),
        "invalid bearer"
    );
    Ok(json!({
        "headers": {"Authorization": [format!("Bearer {}", grant.token)]},
        "expires": expires.to_rfc3339_opts(SecondsFormat::Millis, true),
    }))
}

async fn exchange(identity: Url, secret: &str, uri: &str) -> Result<Value> {
    endpoint(&identity, uri)?;
    let mut response = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()?
        .post(identity)
        .bearer_auth(secret)
        .json(&json!({"audience":uri}))
        .send()
        .await
        .context("request a cache token")?;
    ensure!(
        response.status().is_success(),
        "job identity request returned {}",
        response.status()
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            chunk.len() <= MAX_REPLY - bytes.len(),
            "oversized job identity response"
        );
        bytes.extend_from_slice(&chunk);
    }
    let grant = serde_json::from_slice(&bytes)
        .map_err(|_| anyhow::anyhow!("invalid job identity response"))?;
    credentials(grant)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    ensure!(
        std::env::args_os().skip(1).eq(["get"]),
        "usage: tartan-cache-credential get"
    );
    let mut bytes = Vec::new();
    stdin()
        .lock()
        .take(MAX_REQUEST + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_REQUEST,
        "credential request is too large"
    );
    let Lookup { uri } = serde_json::from_slice(&bytes).context("read cache endpoint")?;
    let identity = std::env::var(ID_TOKEN_URL_ENV_VAR).context("no job identity URL")?;
    let secret = std::env::var(ID_TOKEN_SECRET_ENV_VAR).context("no job identity secret")?;
    let result = exchange(Url::parse(&identity)?, &secret, &uri).await?;
    serde_json::to_writer(stdout().lock(), &result)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_cache_audiences_on_the_same_forge() {
        let issuer =
            Url::parse("https://code.example.com/-/ci/attempts/attempt/identity").expect("url");
        endpoint(
            &issuer,
            "https://code.example.com/-/task-cache/group/sub/project",
        )
        .expect("valid");
        for uri in [
            "https://other.example.com/-/task-cache/group/project",
            "https://code.example.com:4430/-/task-cache/group/project",
            "http://code.example.com/-/task-cache/group/project",
            "https://code.example.com/-/task-cache/no-repository",
            "https://code.example.com/-/task-cache/group/project/",
            "https://code.example.com/-/task-cache/group/project?other",
            "https://code.example.com/-/nix/group/project",
            "https://code.example.com/-/task-cache/group/%2Fproject",
        ] {
            assert!(endpoint(&issuer, uri).is_err(), "{uri}");
        }
    }

    #[test]
    fn bazel_headers_and_expiry_allow_cuenv_to_refresh() {
        let response = credentials(Grant {
            token: "scoped".to_owned(),
            expires_at_ms: 1_000,
        })
        .expect("credentials");
        assert_eq!(
            response,
            json!({
                "headers":{"Authorization":["Bearer scoped"]},
                "expires":"1970-01-01T00:00:01.000Z"
            })
        );
        assert!(
            credentials(Grant {
                token: String::new(),
                expires_at_ms: 1_000
            })
            .is_err()
        );
    }
}
