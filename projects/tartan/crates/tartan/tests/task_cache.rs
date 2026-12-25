//! The HTTP cache from an installed module, including audience-scoped job tokens.

mod common;

use common::{Forge, package};
use reqwest::{Client, StatusCode};
use serde_json::json;
use tartan_extensions::files::sha256;

const EXTENSION: &str = "task-cache.tartan.rawkode.academy";
const REPO: &str = "acme/demo";

async fn install(forge: &Forge, slug: &str, branches: &str, capacity: u64) {
    forge
        .ok("/-/api/tree/acme", json!({"kind":"repo","slug":slug}))
        .await;
    let path = format!("acme/{slug}");
    let cue = format!(
        r#"package tartan
private: true
extensions: "{EXTENSION}": {{
    version: "0.1.0"
    settings: {{
        max_bytes: {capacity}
        push: branches: [{branches}]
    }}
}}
"#
    );
    forge.push_config(&path, Some(&cue)).await;
    forge
        .until_installed(&path, &[&format!("{EXTENSION}@0.1.0")])
        .await;
}

/// cuenv probes the empty blob with HEAD. An authenticated miss is healthy.
async fn cuenv_status(endpoint: &str, token: &str) {
    let fixture = tempfile::tempdir().expect("fixture");
    let root = fixture.path();
    std::fs::create_dir(root.join("cue.mod")).expect("cue.mod");
    std::fs::write(
        root.join("cue.mod/module.cue"),
        "module: \"example.com/cache@v0\"\nlanguage: version: \"v0.14.1\"\n",
    )
    .expect("module");
    std::fs::write(
        root.join("env.cue"),
        format!(
            r#"package cuenv
name: "cache-fixture"
cache: remote: {{
    protocol: "http"
    endpoint: {endpoint:?}
    upload: false
    auth: bearerTokenEnv: "CACHE_READ_TOKEN"
}}
"#
        ),
    )
    .expect("config");
    let command = std::env::var_os("CUENV_BIN").unwrap_or_else(|| "cuenv".into());
    let output = tokio::process::Command::new(command)
        .current_dir(root)
        .env_clear()
        .env("HOME", root)
        .env("PATH", std::env::var_os("PATH").expect("path"))
        .env("CACHE_READ_TOKEN", token)
        .args(["cache", "status", "--output", "json"])
        .kill_on_drop(true)
        .output()
        .await
        .expect("run cuenv cache status");
    assert!(output.status.success(), "cuenv cache status failed");
    let status: serde_json::Value = serde_json::from_slice(&output.stdout).expect("status");
    assert_eq!(status["remote"]["state"], "connected");
    assert_eq!(status["remote"]["upload_enabled"], false);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs the task-cache module and a Rivet engine, run scripts/e2e.sh"]
async fn task_cache_is_private_bounded_and_only_writable_by_the_named_pushes() {
    let forge = Forge::start("task-cache").await;
    let extension = package("TARTAN_TASK_CACHE_PACKAGE");
    forge.publish(&extension, &extension.manifest.raw).await;
    forge
        .ok("/-/api/tree", json!({"kind":"group","slug":"acme"}))
        .await;
    install(&forge, "demo", r#""main""#, 8).await;
    install(&forge, "other", "", 8).await;

    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("HTTP");
    let base = format!("{}/-/task-cache/{REPO}", forge.base);
    let (_, node) = forge.get(&format!("/-/api/tree/{REPO}")).await;
    let signer = common::job_signer(&forge.base, forge.clock.clone());
    let token = |event: &str, ref_name: &str, audience: &str| {
        let job = tartan_forge::JobIdentity {
            repository: REPO.to_owned(),
            repository_id: node["id"].as_str().expect("repository").to_owned(),
            project: "web".to_owned(),
            project_root: ".".to_owned(),
            pipeline: "build".to_owned(),
            ref_name: ref_name.to_owned(),
            sha: "a".repeat(40),
            environment: None,
            event: event.to_owned(),
            run_id: "run_1".to_owned(),
            attempt_id: "att_1".to_owned(),
        };
        signer.sign(&job, audience).expect("signed job").token
    };
    let main = token("push", "refs/heads/main", &base);
    cuenv_status(&base, &forge.token).await;
    let pull = token("pull_request", "refs/heads/main", &base);
    let topic = token("push", "refs/heads/work", &base);
    let tag = token("push", "refs/tags/main", &base);
    let different = token("push", "refs/heads/main", "https://elsewhere.example");
    let blob = format!("{base}/cas/{}", hex::encode(sha256(b"blob")));
    let action = format!("{base}/ac/{}", "a".repeat(64));
    let put = async |url: &str, auth: &str, contents: &'static [u8]| {
        client
            .put(url)
            .bearer_auth(auth)
            .body(contents)
            .send()
            .await
            .expect("PUT")
            .status()
    };
    let get =
        async |url: &str, auth: &str| client.get(url).bearer_auth(auth).send().await.expect("GET");
    for (credential, status) in [(&main, 404), (&pull, 404), (&different, 401)] {
        assert_eq!(get(&blob, credential).await.status().as_u16(), status);
    }
    assert_eq!(
        client.get(&action).send().await.expect("GET").status(),
        StatusCode::UNAUTHORIZED
    );
    for (credential, status) in [
        (&topic, 403),
        (&pull, 403),
        (&tag, 403),
        (&different, 401),
        (&forge.token, 401),
    ] {
        assert_eq!(put(&blob, credential, b"blob").await.as_u16(), status);
        assert_eq!(put(&action, credential, b"data").await.as_u16(), status);
    }
    assert_eq!(put(&blob, &main, b"wrong").await, StatusCode::BAD_REQUEST);
    assert_eq!(get(&blob, &main).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(put(&blob, &main, b"blob").await, StatusCode::CREATED);
    assert_eq!(put(&action, &main, b"\x08\x01").await, StatusCode::CREATED);
    let head = client
        .head(&blob)
        .bearer_auth(&pull)
        .send()
        .await
        .expect("HEAD");
    assert_eq!(head.status(), StatusCode::OK);
    assert_eq!(head.headers()["content-length"], "4");
    for reader in [&topic, &pull, &forge.token] {
        let read = get(&blob, reader).await;
        assert_eq!(read.status(), StatusCode::OK);
        assert_eq!(read.bytes().await.expect("bytes").as_ref(), b"blob");
        assert_eq!(
            get(&action, reader)
                .await
                .bytes()
                .await
                .expect("record")
                .as_ref(),
            b"\x08\x01"
        );
    }
    let other = blob.replace(REPO, "acme/other");
    assert_eq!(get(&other, &main).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        get(&other, &forge.token).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        put(&action, &main, b"123456789").await,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(put(&action, &main, b"12345678").await, StatusCode::CREATED);
    assert_eq!(
        get(&action, &pull)
            .await
            .bytes()
            .await
            .expect("record")
            .as_ref(),
        b"12345678"
    );
    assert_eq!(get(&blob, &pull).await.status(), StatusCode::NOT_FOUND);
}
