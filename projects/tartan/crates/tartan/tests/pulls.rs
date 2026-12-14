//! Exercise the MCP client through the real Tartan API, Git proxy and repository actor.
mod common;

use common::Forge;
use serde_json::json;
use std::{process::Stdio, sync::Arc};
use tartan_forge::{WalgitClient, identity_handle};
use tartan_identity_api::{AdminCreateToken, TokenRequest, TokenScope};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
};

async fn scoped(forge: &Forge, scopes: Vec<TokenScope>, repo: &str) -> String {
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
        .secret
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
    let scopes = vec![TokenScope::Read, TokenScope::Write];
    let config = json!({
        "origin":forge.base,
        "writer":scoped(&forge,scopes.clone(),"acme/api").await,
        "reader":scoped(&forge,vec![TokenScope::Read],"acme/api").await,
        "other":scoped(&forge,scopes,"acme/other").await,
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
    forge.stop().await;
}
