//! Exercise the MCP client through the real Tartan API, Git proxy and repository actor.
mod common;

use common::Forge;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{process::Stdio, sync::Arc};
use tartan_forge::{WalgitClient, identity_handle};
use tartan_identity_api::{
    AdminCreateToken, AdminRevokeToken, GitLease, NewToken, TokenRequest, TokenScope,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
};

async fn scoped(forge: &Forge, scopes: Vec<TokenScope>, repo: &str) -> NewToken {
    identity_handle(&forge.client)
        .expect("identity")
        .send(AdminCreateToken {
            owner: forge.identity.owner.clone(),
            request: TokenRequest {
                name: format!("mcp-{repo}-{}", scopes.len()),
                scopes,
                repos: Some(vec![repo.to_owned()]),
                expires_in_days: 1,
            },
        })
        .await
        .expect("identity answers")
        .expect("test token")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires node, npm ci in mcp, git http-backend and Rivet"]
async fn clone_push_and_draft() {
    let mut node = Command::new("node")
        .arg("../../mcp/e2e.js")
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("node");
    let mut lines = BufReader::new(node.stdout.take().expect("stdout")).lines();
    let port: u16 = lines
        .next_line()
        .await
        .expect("port")
        .expect("fixture ready")
        .parse()
        .expect("port number");
    let host = WalgitClient::new(
        &format!("http://127.0.0.1:{port}"),
        Some("fixture-host".into()),
    );
    let forge = Forge::start_with_host(
        "pulls",
        Default::default(),
        Default::default(),
        Some(Arc::new(host)),
    )
    .await;
    forge
        .ok("/-/api/tree", json!({"kind":"group","slug":"acme"}))
        .await;
    forge
        .ok("/-/api/tree/acme", json!({"kind":"repo","slug":"api"}))
        .await;
    forge
        .ok("/-/api/tree/acme", json!({"kind":"repo","slug":"other"}))
        .await;
    assert_eq!(
        forge
            .post("/-/api/tree/acme/api/-/git-lease", json!({"push":true}))
            .await
            .0,
        403,
        "unrestricted PAT cannot delegate"
    );
    let scopes = vec![TokenScope::Read, TokenScope::Write];
    let writer = scoped(&forge, scopes.clone(), "acme/api").await;
    let config = json!({
        "origin":forge.base,
        "writer":writer.secret,
        "reader":scoped(&forge,vec![TokenScope::Read],"acme/api").await.secret,
        "other":scoped(&forge,scopes,"acme/other").await.secret,
    });
    node.stdin
        .take()
        .expect("stdin")
        .write_all(config.to_string().as_bytes())
        .await
        .expect("configure fixture");
    let status = tokio::time::timeout(std::time::Duration::from_secs(60), node.wait())
        .await
        .expect("fixture timeout")
        .expect("node status");
    assert!(status.success());
    let (status, draft) = forge.get("/-/api/tree/acme/api/-/pulls/1").await;
    assert_eq!(status, 200);
    assert_eq!(draft["draft"], true);
    assert_eq!(draft["head"], "feature/test");
    assert_eq!(forge.get("/-/api/tree/acme/api/-/pulls/2").await.0, 404);
    let events = forge.get("/-/api/tree/acme/api/-/activity").await.1;
    assert_eq!(
        events["events"]
            .as_array()
            .expect("events")
            .iter()
            .filter(|e| e["type"] == "pull.drafted")
            .count(),
        1
    );
    assert_eq!(draft["author"], writer.token.account);
    check_lease_lifetime(&forge, writer).await;
    forge.stop().await;
}

// Exercise the actual gateway after the fixture Git host has stopped. Rejected
// requests must terminate at the gateway, before any attempt to forward.
async fn check_lease_lifetime(forge: &Forge, writer: NewToken) {
    let url = format!("{}/-/api/tree/acme/api/-/git-lease", forge.base);
    let issue = async || {
        let response = forge
            .http
            .post(&url)
            .bearer_auth(&writer.secret)
            .json(&json!({"push":false}))
            .send()
            .await
            .expect("lease response");
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["cache-control"], "no-store");
        response.json::<GitLease>().await.expect("lease")
    };
    let git_status = async |lease: &GitLease| {
        forge
            .http
            .get(format!(
                "{}/acme/api.git/info/refs?service=git-receive-pack",
                forge.base
            ))
            .bearer_auth(&lease.secret)
            .send()
            .await
            .expect("Git response")
            .status()
    };
    let key = format!("tartan_runner_{}", "a".repeat(64));
    let fingerprint = hex::encode(Sha256::digest(key.as_bytes()));
    let remote = forge
        .http
        .post(&url)
        .bearer_auth(&writer.secret)
        .json(&json!({"push":false,"runner_sha256":fingerprint}))
        .send()
        .await
        .expect("remote issue")
        .json::<serde_json::Value>()
        .await
        .expect("grant");
    assert!(remote.get("secret").is_none());
    let grant = remote["grant_id"].as_str().expect("grant id");
    let try_runner = async |repo: &str, with_key: bool, with_grant: bool| {
        let mut req = forge.http.get(format!(
            "{}/{repo}.git/info/refs?service=git-receive-pack",
            forge.base
        ));
        if with_key {
            req = req.bearer_auth(&key);
        }
        if with_grant {
            req = req.header("X-Tartan-Grant", grant);
        }
        req.send().await.expect("git grant").status()
    };
    assert_eq!(try_runner("acme/api", true, true).await, 403);
    assert_eq!(try_runner("acme/api", false, true).await, 401);
    assert_eq!(try_runner("acme/api", true, false).await, 401);
    assert_eq!(try_runner("acme/other", true, true).await, 401);
    forge.clock.advance(std::time::Duration::from_secs(301));
    assert_eq!(try_runner("acme/api", true, true).await, 401);
    let first = issue().await;
    assert_eq!(git_status(&first).await, 403);
    let cross_repo = forge
        .http
        .get(format!(
            "{}/acme/other.git/info/refs?service=git-upload-pack",
            forge.base
        ))
        .bearer_auth(&first.secret)
        .send()
        .await
        .expect("other repository");
    assert_eq!(cross_repo.status(), 401);
    let api = forge
        .http
        .get(format!("{}/-/api/tree/acme/api", forge.base))
        .bearer_auth(&first.secret)
        .send()
        .await
        .expect("API response");
    assert_eq!(api.status(), 401);
    let second = issue().await;
    assert_eq!(git_status(&first).await, 401);
    assert_eq!(git_status(&second).await, 403);
    forge.clock.advance(std::time::Duration::from_secs(301));
    assert_eq!(git_status(&second).await, 401);
    let third = issue().await;
    assert_eq!(git_status(&third).await, 403);
    identity_handle(&forge.client)
        .expect("identity")
        .send(AdminRevokeToken {
            owner: forge.identity.owner.clone(),
            id: writer.token.id,
        })
        .await
        .expect("identity answers")
        .expect("revoked");
    assert_eq!(git_status(&third).await, 401);
    let refused = forge
        .http
        .post(&url)
        .bearer_auth(&writer.secret)
        .json(&json!({"push":true}))
        .send()
        .await
        .expect("lease response");
    assert!(refused.status().is_client_error());
}
