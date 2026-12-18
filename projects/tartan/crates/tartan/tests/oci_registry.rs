//! Images in the forge's OCI registry (spec forge-oci-registry): pushed under a repository's
//! path with a Tartan access token, pulled by its readers, mounted across images, and recorded
//! as `registry.*` events on the repository.
//!
//! Needs a Rivet engine binary: set `RIVET_ENGINE_BINARY_PATH` (see `scripts/e2e.sh`).

mod common;

use common::Forge;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn digest(bytes: &[u8]) -> String {
    format!("sha256:{}", hex::encode(Sha256::digest(bytes)))
}

fn header(response: &reqwest::Response, name: &str) -> String {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

/// A registry request, with the owner's token as the Basic password when `signed_in`.
fn request(forge: &Forge, method: Method, path: &str, signed_in: bool) -> reqwest::RequestBuilder {
    let builder = forge.http.request(method, format!("{}{path}", forge.base));
    if signed_in {
        builder.basic_auth("tartan", Some(&forge.token))
    } else {
        builder
    }
}

async fn send(builder: reqwest::RequestBuilder) -> reqwest::Response {
    builder.send().await.expect("the gateway answers")
}

/// Pushes `bytes` as a blob of `image` in one request.
async fn push_blob(forge: &Forge, image: &str, bytes: &[u8]) -> String {
    let digest = digest(bytes);
    let response = send(
        request(
            forge,
            Method::POST,
            &format!("/v2/{image}/blobs/uploads/?digest={digest}"),
            true,
        )
        .body(bytes.to_vec()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CREATED, "{image} {digest}");
    assert_eq!(header(&response, "docker-content-digest"), digest);
    digest
}

fn manifest(config: &str, layers: &[(&str, usize)], revision: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.manifest.v1+json",
        "config": {"mediaType": "application/vnd.oci.image.config.v1+json", "digest": config, "size": 2},
        "layers": layers.iter().map(|(digest, size)| json!({
            "mediaType": "application/vnd.oci.image.layer.v1.tar+gzip",
            "digest": digest,
            "size": size,
        })).collect::<Vec<_>>(),
        "annotations": {"org.opencontainers.image.revision": revision},
    }))
    .expect("json")
}

async fn put_manifest(
    forge: &Forge,
    image: &str,
    reference: &str,
    body: &[u8],
) -> reqwest::Response {
    send(
        request(
            forge,
            Method::PUT,
            &format!("/v2/{image}/manifests/{reference}"),
            true,
        )
        .header("content-type", "application/vnd.oci.image.manifest.v1+json")
        .body(body.to_vec()),
    )
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn repositories_hold_the_images_pushed_under_their_path() {
    let forge = Forge::start("oci-registry").await;
    for (path, body) in [
        ("/-/api/tree", json!({"kind": "group", "slug": "acme"})),
        ("/-/api/tree/acme", json!({"kind": "repo", "slug": "api"})),
    ] {
        forge.ok(path, body).await;
    }
    forge
        .put(
            "/-/api/subscribers/registry",
            json!({"pattern": "registry.>"}),
        )
        .await;

    // `/v2/` asks for a credential, so clients log in, and accepts a Tartan token.
    let base = send(request(&forge, Method::GET, "/v2/", false)).await;
    assert_eq!(base.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(header(&base, "www-authenticate"), "Basic realm=\"Tartan\"");
    let base = send(request(&forge, Method::GET, "/v2/", true)).await;
    assert_eq!(base.status(), StatusCode::OK);
    let wrong = send(
        forge
            .http
            .get(format!("{}/v2/", forge.base))
            .basic_auth("tartan", Some("tartan_pat_not_a_token")),
    )
    .await;
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    for forged in [
        "tartan_oauth_api_forged_secret",
        "tartan_oauth_git_forged_secret",
        &format!(
            "tartan_ci_att_01jfz8k2n3p4q5r6s7t8v9w0xy_{}",
            "a".repeat(64)
        ),
    ] {
        let resp = send(
            forge
                .http
                .get(format!("{}/v2/", forge.base))
                .basic_auth("tartan", Some(forged)),
        )
        .await;
        assert_eq!(
            resp.status(),
            StatusCode::UNAUTHORIZED,
            "forged token {forged} must be rejected at GET /v2/"
        );
    }

    // Pushing needs a credential.
    let anonymous = send(request(
        &forge,
        Method::POST,
        "/v2/acme/api/blobs/uploads/",
        false,
    ))
    .await;
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        header(&anonymous, "www-authenticate"),
        "Basic realm=\"Tartan\""
    );

    // A blob in one request, and a layer in chunks.
    let config = push_blob(&forge, "acme/api", b"{}").await;
    let layer: Vec<u8> = (0..200_000_u32).map(|i| (i % 251) as u8).collect();
    let layer_digest = digest(&layer);
    let started = send(request(
        &forge,
        Method::POST,
        "/v2/acme/api/blobs/uploads/",
        true,
    ))
    .await;
    assert_eq!(started.status(), StatusCode::ACCEPTED);
    let mut location = header(&started, "location");
    assert!(
        location.starts_with("/v2/acme/api/blobs/uploads/"),
        "{location}"
    );
    let (first, second) = layer.split_at(120_000);
    let mut offset = 0;
    for chunk in [first, second] {
        let patched = send(
            request(&forge, Method::PATCH, &location, true)
                .header(
                    "content-range",
                    format!("{}-{}", offset, offset + chunk.len() - 1),
                )
                .header("content-type", "application/octet-stream")
                .body(chunk.to_vec()),
        )
        .await;
        assert_eq!(patched.status(), StatusCode::ACCEPTED);
        offset += chunk.len();
        assert_eq!(header(&patched, "range"), format!("0-{}", offset - 1));
        location = header(&patched, "location");
    }
    // A chunk that does not continue the upload is refused.
    let gap = send(
        request(&forge, Method::PATCH, &location, true)
            .header("content-range", "5-9")
            .body(vec![0_u8; 5]),
    )
    .await;
    assert_eq!(gap.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    let done = send(request(
        &forge,
        Method::PUT,
        &format!("{location}?digest={layer_digest}"),
        true,
    ))
    .await;
    assert_eq!(done.status(), StatusCode::CREATED);
    assert_eq!(header(&done, "docker-content-digest"), layer_digest);
    let finished = send(request(&forge, Method::GET, &location, true)).await;
    assert_eq!(
        finished.status(),
        StatusCode::NOT_FOUND,
        "a finished session is gone"
    );

    // A manifest naming a blob the image does not hold is refused.
    let missing = digest(b"never pushed");
    let refused = put_manifest(
        &forge,
        "acme/api",
        "v1",
        &manifest(&config, &[(&missing, 12)], "abc"),
    )
    .await;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    let body: Value = refused.json().await.expect("json");
    assert_eq!(body["errors"][0]["code"], "MANIFEST_BLOB_UNKNOWN", "{body}");

    // The manifest, by tag.
    let image_manifest = manifest(&config, &[(&layer_digest, layer.len())], "abc123");
    let manifest_digest = digest(&image_manifest);
    let pushed = put_manifest(&forge, "acme/api", "v1", &image_manifest).await;
    assert_eq!(pushed.status(), StatusCode::CREATED);
    assert_eq!(header(&pushed, "docker-content-digest"), manifest_digest);
    assert_eq!(
        header(&pushed, "location"),
        format!("/v2/acme/api/manifests/{manifest_digest}")
    );

    // Readers pull it; the repository is public, so anyone may.
    for signed_in in [true, false] {
        let pulled = send(request(
            &forge,
            Method::GET,
            "/v2/acme/api/manifests/v1",
            signed_in,
        ))
        .await;
        assert_eq!(pulled.status(), StatusCode::OK);
        assert_eq!(
            header(&pulled, "content-type"),
            "application/vnd.oci.image.manifest.v1+json"
        );
        assert_eq!(header(&pulled, "docker-content-digest"), manifest_digest);
        assert_eq!(pulled.bytes().await.expect("body").to_vec(), image_manifest);
        let blob = send(request(
            &forge,
            Method::GET,
            &format!("/v2/acme/api/blobs/{layer_digest}"),
            signed_in,
        ))
        .await;
        assert_eq!(blob.status(), StatusCode::OK);
        assert_eq!(blob.bytes().await.expect("body").to_vec(), layer);
    }
    let by_digest = send(request(
        &forge,
        Method::HEAD,
        &format!("/v2/acme/api/manifests/{manifest_digest}"),
        false,
    ))
    .await;
    assert_eq!(by_digest.status(), StatusCode::OK);
    let tags: Value = send(request(
        &forge,
        Method::GET,
        "/v2/acme/api/tags/list",
        false,
    ))
    .await
    .json()
    .await
    .expect("json");
    assert_eq!(tags, json!({"name": "acme/api", "tags": ["v1"]}));
    let unknown = send(request(
        &forge,
        Method::GET,
        "/v2/acme/api/manifests/v2",
        false,
    ))
    .await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    let no_repo = send(request(
        &forge,
        Method::GET,
        "/v2/acme/nope/manifests/v1",
        false,
    ))
    .await;
    assert_eq!(no_repo.status(), StatusCode::NOT_FOUND);

    // A sub-image of the same repository holds only what was pushed or mounted to it.
    let elsewhere = send(request(
        &forge,
        Method::HEAD,
        &format!("/v2/acme/api/worker/blobs/{layer_digest}"),
        false,
    ))
    .await;
    assert_eq!(elsewhere.status(), StatusCode::NOT_FOUND);
    let mounted = send(request(
        &forge,
        Method::POST,
        &format!("/v2/acme/api/worker/blobs/uploads/?mount={layer_digest}&from=acme/api"),
        true,
    ))
    .await;
    assert_eq!(mounted.status(), StatusCode::CREATED);
    let mounted = send(request(
        &forge,
        Method::POST,
        &format!("/v2/acme/api/worker/blobs/uploads/?mount={config}&from=acme/api"),
        true,
    ))
    .await;
    assert_eq!(mounted.status(), StatusCode::CREATED);
    let worker = put_manifest(&forge, "acme/api/worker", "latest", &image_manifest).await;
    assert_eq!(worker.status(), StatusCode::CREATED);
    // A mount of a blob the source does not hold opens an upload instead.
    let fallback = send(request(
        &forge,
        Method::POST,
        &format!("/v2/acme/api/worker/blobs/uploads/?mount={missing}&from=acme/api"),
        true,
    ))
    .await;
    assert_eq!(fallback.status(), StatusCode::ACCEPTED);

    // Pushing the same manifest under the same tag again records nothing new.
    let again = put_manifest(&forge, "acme/api", "v1", &image_manifest).await;
    assert_eq!(again.status(), StatusCode::CREATED);

    // Module names stay read only.
    let module = send(request(
        &forge,
        Method::POST,
        "/v2/tartan.rawkode.academy/x/blobs/uploads/",
        true,
    ))
    .await;
    assert_eq!(module.status(), StatusCode::METHOD_NOT_ALLOWED);

    let events = forge
        .until(
            "registry events",
            async || Value::from(forge.received("registry").await),
            |events| events.as_array().is_some_and(|list| list.len() >= 4),
        )
        .await;
    let summary: Vec<(String, String, Option<String>)> = events
        .as_array()
        .expect("events")
        .iter()
        .map(|event| {
            (
                event["type"].as_str().unwrap_or_default().to_owned(),
                event["data"]["image"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                event["data"]["tag"].as_str().map(str::to_owned),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (
                "registry.manifest.pushed".into(),
                "acme/api".into(),
                Some("v1".into())
            ),
            (
                "registry.tag.updated".into(),
                "acme/api".into(),
                Some("v1".into())
            ),
            (
                "registry.manifest.pushed".into(),
                "acme/api/worker".into(),
                Some("latest".into())
            ),
            (
                "registry.tag.updated".into(),
                "acme/api/worker".into(),
                Some("latest".into())
            ),
        ],
        "{events}"
    );
    let pushed = &events[0]["data"];
    assert_eq!(pushed["digest"], manifest_digest);
    assert_eq!(
        pushed["annotations"]["org.opencontainers.image.revision"],
        "abc123"
    );
    assert!(
        pushed["pusher"]
            .as_str()
            .is_some_and(|p| p.starts_with("acct_")),
        "{pushed}"
    );

    let image = std::env::var("TARTAN_E2E_IMAGE").ok();
    if image.is_some() || std::env::var_os("TARTAN_DOCKER_E2E").is_some() {
        docker_pushes_and_pulls(&forge, image.as_deref()).await;
    }

    forge.stop().await;
}

/// Runs `docker` with `args`, feeding `stdin`, and answers its output; panics when it fails.
async fn docker(args: &[&str], stdin: Option<&str>) -> String {
    use tokio::io::AsyncWriteExt;
    let mut child = tokio::process::Command::new("docker")
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("docker runs");
    let mut input = child.stdin.take().expect("stdin");
    if let Some(text) = stdin {
        input.write_all(text.as_bytes()).await.expect("write");
    }
    drop(input);
    let output = child.wait_with_output().await.expect("docker finishes");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "docker {args:?}: {text}");
    text
}

/// With a Docker daemon running and `TARTAN_E2E_IMAGE` naming a local image (CI sets it to the
/// Tartan image it just built), or `TARTAN_DOCKER_E2E` set (an image built here from scratch):
/// `docker login`, a push of the image under `acme/api`, and a pull after removing it locally,
/// which must give back the digest that was pushed. Docker reaches a registry on 127.0.0.1
/// over plain HTTP.
async fn docker_pushes_and_pulls(forge: &Forge, source: Option<&str>) {
    let host = forge.base.trim_start_matches("http://");
    let (source, sub_name) = match source {
        Some(source) => (source.to_owned(), "tartan"),
        None => {
            let dir = tempfile::tempdir().expect("dir");
            std::fs::write(dir.path().join("hello.txt"), "hello from tartan\n").expect("write");
            std::fs::write(
                dir.path().join("Dockerfile"),
                "FROM scratch\nCOPY hello.txt /hello.txt\nLABEL org.opencontainers.image.revision=abc\n",
            )
            .expect("write");
            let built = "tartan-registry-e2e:scratch".to_owned();
            let context = dir.path().to_str().expect("utf-8");
            docker(&["build", "-q", "-t", &built, context], None).await;
            (built, "docker")
        }
    };
    let image = format!("{host}/acme/api/{sub_name}:ci");
    docker(&["tag", &source, &image], None).await;
    docker(
        &["login", host, "-u", "tartan", "--password-stdin"],
        Some(&forge.token),
    )
    .await;
    let pushed = docker(&["push", &image], None).await;
    let digest = pushed
        .split_whitespace()
        .find(|word| word.starts_with("sha256:"))
        .unwrap_or_else(|| panic!("docker push names a digest: {pushed}"))
        .to_owned();
    let head = send(request(
        forge,
        Method::HEAD,
        &format!("/v2/acme/api/{sub_name}/manifests/ci"),
        true,
    ))
    .await;
    assert_eq!(head.status(), StatusCode::OK);
    assert_eq!(header(&head, "docker-content-digest"), digest);

    docker(&["image", "rm", &image], None).await;
    docker(&["pull", &image], None).await;
    let repo_digests = docker(
        &[
            "image",
            "inspect",
            "--format",
            "{{json .RepoDigests}}",
            &image,
        ],
        None,
    )
    .await;
    assert!(
        repo_digests.contains(&format!("{host}/acme/api/{sub_name}@{digest}")),
        "the pulled image is the pushed one: {repo_digests}"
    );
    docker(&["logout", host], None).await;
    let tags: Value = send(request(
        forge,
        Method::GET,
        &format!("/v2/acme/api/{sub_name}/tags/list"),
        false,
    ))
    .await
    .json()
    .await
    .expect("json");
    assert_eq!(
        tags,
        json!({"name": format!("acme/api/{sub_name}"), "tags": ["ci"]})
    );
}
