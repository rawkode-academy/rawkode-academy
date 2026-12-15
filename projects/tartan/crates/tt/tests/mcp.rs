//! Exercise the actual stdio binary against a local project, including what reaches HTTP.

use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result};
use axum::Json;
use axum::http::{HeaderMap, Method, Uri};
use axum::routing::any;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader, Lines};
use tokio::process::{ChildStdin, ChildStdout, Command};
use tokio::time::timeout;

async fn send(stdin: &mut ChildStdin, request: Value) -> Result<()> {
    stdin.write_all(format!("{request}\n").as_bytes()).await?;
    Ok(())
}

async fn receive(stdout: &mut Lines<BufReader<ChildStdout>>) -> Result<Value> {
    let text = timeout(Duration::from_secs(10), stdout.next_line())
        .await??
        .context("server closed the pipe")?;
    assert!(!text.contains("tartan_pat_"));
    Ok(serde_json::from_str(&text)?)
}

#[tokio::test]
async fn stdio_session_binds_scope_and_pins_reads_even_with_a_write_token() -> Result<()> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}", listener.local_addr()?);
    let log = Arc::new(Mutex::new(Vec::new()));
    let calls = log.clone();
    let app =
        axum::Router::new().fallback(any(move |uri: Uri, method: Method, headers: HeaderMap| {
            let calls = calls.clone();
            async move {
                assert_eq!(headers["authorization"], "Bearer tartan_pat_testing");
                calls
                    .lock()
                    .expect("calls")
                    .push((method.clone(), uri.to_string()));
                if method == Method::POST {
                    return Json(json!({"ok":true}));
                }
                let tool = |name: &str, access: &str| {
                    json!({
                        "name":name,"access":access,"extension":"issues.example","pin":"123.abc",
                        "version":"1.0.0","input":{"type":"object"}
                    })
                };
                Json(json!([
                    tool("list", "read"),
                    tool("comment", "participate"),
                    tool("close", "write")
                ]))
            }
        }));
    let api = tokio::spawn(async move { axum::serve(listener, app).await });
    let home = tempfile::tempdir()?;
    let mut child = Command::new(env!("CARGO_BIN_EXE_tt"))
        .env_clear()
        .env("HOME", home.path())
        .env("FORGE_TOKEN", "tartan_pat_testing")
        .args([
            "mcp",
            "acme/mono",
            "--forge",
            &origin,
            "--project",
            "api",
            "--token-env",
            "FORGE_TOKEN",
            "--allow-write",
            "issues.example/comment",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut stdin = child.stdin.take().context("stdin")?;
    let mut stdout = BufReader::new(child.stdout.take().context("stdout")?).lines();
    let request = |id: u32, method: &str, params: Value| {
        json!({
            "jsonrpc":"2.0","id":id,"method":method,"params":params
        })
    };
    stdin.write_all(b"bad-json\n").await?;
    assert_eq!(receive(&mut stdout).await?["error"]["code"], -32700);
    stdin.write_all(&vec![b' '; 1024 * 1024 + 1]).await?;
    send(&mut stdin, request(99, "ping", json!({}))).await?;
    assert_eq!(receive(&mut stdout).await?["error"]["code"], -32600);
    send(
        &mut stdin,
        request(1, "initialize", json!({"protocolVersion":"2025-06-18"})),
    )
    .await?;
    assert_eq!(
        receive(&mut stdout).await?["result"]["protocolVersion"],
        "2025-06-18"
    );
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    )
    .await?;
    send(&mut stdin, request(2, "tools/list", json!({}))).await?;
    let response = receive(&mut stdout).await?;
    assert_eq!(response["id"], 2);
    let tools = response["result"]["tools"].as_array().context("tools")?;
    let names: Vec<_> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    let list = names
        .iter()
        .find(|s| s.starts_with("x_issues_list_"))
        .context("list")?;
    let comment = names
        .iter()
        .find(|s| s.starts_with("x_issues_comment_"))
        .context("comment")?;
    assert!(!names.iter().any(|s| s.contains("close")));
    // A notification carrying a write must be ignored, even when the named tool is allowed.
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0","method":"tools/call","params":{"name":comment}}),
    )
    .await?;
    for (name, denied) in [(*list, false), (*comment, false), ("../admin", true)] {
        send(
            &mut stdin,
            request(3, "tools/call", json!({"name":name,"arguments":{}})),
        )
        .await?;
        let reply = receive(&mut stdout).await?;
        assert_eq!(reply["result"]["isError"], denied, "{reply}");
        if !denied {
            assert_eq!(reply["result"]["structuredContent"]["ok"], true);
        }
    }
    drop(stdin);
    assert!(
        timeout(Duration::from_secs(10), child.wait())
            .await??
            .success()
    );
    api.abort();
    let root = "/-/api/tree/acme/mono/-/projects/api";
    let prefix = format!("{root}/extensions/issues.example/tools");
    assert_eq!(
        *log.lock().expect("calls"),
        vec![
            (Method::GET, format!("{root}/tools")),
            (
                Method::POST,
                format!("{prefix}/list?tool_pin=123.abc&read_only=true")
            ),
            (
                Method::POST,
                format!("{prefix}/comment?tool_pin=123.abc&read_only=false")
            ),
        ]
    );
    Ok(())
}
