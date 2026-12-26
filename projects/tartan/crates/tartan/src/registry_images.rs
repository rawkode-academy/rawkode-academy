//! Images in the forge's OCI registry: content pushed under a repository's path, so a
//! repository's CI can push the images it builds to the forge that hosts its code.
//!
//! An image's name is a repository's path, optionally followed by sub-names: `acme/api` and
//! `acme/api/worker` both belong to the repository `acme/api`. Pulling needs the rights a Git
//! fetch of the repository needs, pushing the `images.push` permission, checked with the same
//! credentials ([`crate::git_proxy::tartan_person`]): a Tartan access token, CLI session or
//! MCP Git token, sent as the Basic password (`docker login -u <anything> --password-stdin`) or
//! as a bearer. A public repository's images can be pulled with no credential.
//!
//! Blobs are stored once by digest in the object store, whichever image they were pushed to;
//! the repository's actor records which blobs, manifests and tags each of its images holds,
//! and an image serves only what it holds. A blob another image holds is mounted with
//! `POST …/blobs/uploads/?mount=<digest>&from=<name>` when the caller may pull `<name>`.
//!
//! Upload sessions live in this gateway's memory: a restart forgets them and clients start the
//! upload again. A small upload is buffered; past [`BUFFER_MAX`] it streams to the object store
//! as a multipart upload. A blob sent whole, in the request that names its digest, streams
//! straight to its digest's path. One sent in chunks streams to `registry/uploads/<id>` and is
//! copied when it completes, because its digest comes last. Either way the gateway hashes as it
//! goes and never holds a large blob. A completion that failed in the store can be sent again.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use object_store::path::Path;
use object_store::{ObjectStore, ObjectStoreExt, PutPayload, WriteMultipart};
use sha2::{Digest, Sha256};
use tartan_config::access::IMAGES_PUSH;
use tartan_forge::{
    ListOciTags, NodeInfo, NodeKind, NodePath, OciBlobQuery, PutOciManifest, PutOciManifestReply,
    RecordOciBlob, ResolveOciManifest, repo_handle,
};
use tracing::Instrument as _;

use crate::gateway::GatewayState;
use crate::git_proxy::Refusal;
use crate::registry::{
    DIGEST, DIGEST_HEADER, MANIFEST_TYPES, RegistryError, RegistryStore, Route, TagPage,
    blob_response, check_name, digest_of, insert, manifest_response, tag_list, valid_tag,
};

/// Uploads up to this size are buffered in memory and stored with one put.
const BUFFER_MAX: usize = 8 * 1024 * 1024;
/// The largest blob the registry accepts.
const BLOB_MAX: u64 = 10 * 1024 * 1024 * 1024;
/// The largest manifest the registry accepts, as other registries do.
const MANIFEST_MAX: usize = 4 * 1024 * 1024;
/// An upload session left this long is dropped.
const UPLOAD_TTL: Duration = Duration::from_secs(60 * 60);
/// Hard cap on concurrent open blob upload sessions per gateway process.
const MAX_UPLOAD_SESSIONS: usize = 256;
/// Multipart parts uploaded at once per session.
const PART_CONCURRENCY: usize = 4;
/// Uploads up to this size are copied to their digest's path by the store itself. It answers only
/// when the copy is done, R2 copies about 12 MB a second, and a request gets 30 seconds.
const STORE_COPY_MAX: u64 = 64 * 1024 * 1024;
/// The parts a larger upload is copied in.
const COPY_PART: u64 = 8 * 1024 * 1024;

/// One request to an image resource.
pub(crate) struct Request {
    pub(crate) method: Method,
    pub(crate) query: BTreeMap<String, String>,
    pub(crate) headers: HeaderMap,
    pub(crate) body: Body,
}

/// An image: the repository that holds it and its name below the repository's path.
struct Image {
    repo: NodeInfo,
    /// The full name, `<repository path>[/<sub-name>]`.
    full: String,
    /// The part after the repository's path, `""` for the repository's own image.
    name: String,
}

/// The image `full` names: the shortest prefix of it that is a repository, and the rest.
async fn image(state: &GatewayState, full: &str) -> Result<Image, RegistryError> {
    let segments: Vec<&str> = full.split('/').collect();
    for len in 1..=segments.len() {
        let Ok(path) = segments[..len].join("/").parse::<NodePath>() else {
            break;
        };
        match state.tree.resolve(&state.client, &path).await? {
            Some(node) if node.kind == NodeKind::Repo => {
                return Ok(Image {
                    repo: node,
                    full: full.to_owned(),
                    name: segments[len..].join("/"),
                });
            }
            Some(_) => continue,
            None => break,
        }
    }
    Err(RegistryError::name_unknown(full))
}

/// The account a request acts as on `image`, once its rights admit it (`images.push` to push).
/// `None` for an anonymous pull of a public repository's image.
async fn authorize(
    state: &GatewayState,
    headers: &HeaderMap,
    image: &Image,
    write: bool,
) -> Result<Option<String>, RegistryError> {
    if let Some(secret) = crate::git_proxy::presented_secret(headers)
        && let Some((attempt_id, grant)) = tartan_forge::ci::registry::parse_grant(&secret)
    {
        if write || tartan_forge::ci::registry::grant_covers(attempt_id, &image.name) {
            return authorize_grant(state, image, attempt_id, grant).await;
        }
        // Reading anything else, such as a base image from the same forge, is anonymous.
        return if crate::tree_routes::is_private(state, &image.repo).await? {
            Err(RegistryError::denied(
                "a CI grant may not read this private repository",
            ))
        } else {
            Ok(None)
        };
    }
    if write && tartan_forge::ci::registry::is_quarantine(&image.name) {
        // BuildKit sends its first request without the login it holds, and presents it only when
        // challenged.
        return Err(if crate::git_proxy::presented_secret(headers).is_none() {
            RegistryError::unauthorized("sign in with a CI attempt's grant to push to a ci/ image")
        } else {
            RegistryError::denied("only a CI attempt's grant may push to a ci/ image")
        });
    }
    let images: &[&str] = &[IMAGES_PUSH];
    let person =
        crate::git_proxy::tartan_person(state, headers, &image.repo, write.then_some(images)).await;
    match person {
        Ok(Some(person)) => Ok(Some(person.account)),
        Ok(None) if write => Err(RegistryError::unauthorized(
            "sign in with a Tartan access token to push",
        )),
        Ok(None) => {
            if crate::tree_routes::is_private(state, &image.repo).await? {
                Err(RegistryError::unauthorized(
                    "sign in to pull from this repository",
                ))
            } else {
                Ok(None)
            }
        }
        Err(Refusal::Challenge(message)) => Err(RegistryError::unauthorized(message)),
        Err(Refusal::Forbidden(message)) => Err(RegistryError::denied(message)),
        Err(Refusal::Unknown) => Err(RegistryError::name_unknown(&image.full)),
        Err(Refusal::Failed(response)) => {
            let status = response.status();
            if status == StatusCode::FORBIDDEN {
                Err(RegistryError::denied("this credential may not do that"))
            } else if status == StatusCode::UNAUTHORIZED {
                Err(RegistryError::unauthorized("this credential is not valid"))
            } else {
                Err(RegistryError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "UNAVAILABLE",
                    "temporarily unavailable",
                ))
            }
        }
    }
}

/// A CI attempt's registry grant: good only for the attempt's quarantine image in its own
/// repository, while the attempt is dispatching or running.
async fn authorize_grant(
    state: &GatewayState,
    image: &Image,
    attempt_id: &str,
    grant: &str,
) -> Result<Option<String>, RegistryError> {
    if !tartan_forge::ci::registry::grant_covers(attempt_id, &image.name) {
        return Err(RegistryError::denied(
            "a CI grant may only use its attempt's ci/<attempt> image",
        ));
    }
    let unavailable = |_| {
        RegistryError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "UNAVAILABLE",
            "temporarily unavailable",
        )
    };
    let live =
        tartan_forge::ci_ledger_handle(&state.client, &image.repo.id, image.repo.pool.clone())
            .map_err(unavailable)?
            .send(tartan_forge::CheckRegistryGrant {
                attempt_id: attempt_id.to_owned(),
                secret: grant.to_owned(),
            })
            .await
            .map_err(unavailable)?;
    if live {
        Ok(Some(format!("ci:{attempt_id}")))
    } else {
        Err(RegistryError::unauthorized(
            "this CI grant is not valid or its attempt has ended",
        ))
    }
}

/// `GET /v2/`: 401 with a challenge when no credential is presented, so clients log in; 200
/// for a valid Tartan credential (access token, CLI session, MCP OAuth token, or active CI
/// registry grant); 401 for any invalid credential.
pub(crate) async fn check_login(
    state: &GatewayState,
    headers: &HeaderMap,
) -> Result<(), RegistryError> {
    let span = tracing::info_span!("oci.check_login", outcome = tracing::field::Empty);
    let result = check_login_inner(state, headers)
        .instrument(span.clone())
        .await;
    let outcome = if result.is_ok() { "ok" } else { "error" };
    span.record("outcome", outcome);
    tartan_telemetry::metrics().record_oci_request("check_login", outcome);
    result
}

async fn check_login_inner(state: &GatewayState, headers: &HeaderMap) -> Result<(), RegistryError> {
    let Some(secret) = crate::git_proxy::presented_secret(headers) else {
        return Err(RegistryError::unauthorized("sign in to use the registry"));
    };
    if let Some((attempt_id, grant)) = tartan_forge::ci::registry::parse_grant(&secret) {
        let slots = tartan_forge::ci_control_handle(&state.client)?
            .send(tartan_forge::ListCiSlots {})
            .await?;
        let valid = slots.iter().any(|slot| {
            slot.attempt_id == attempt_id
                && tartan_forge::ci::registry::secrets_match(
                    grant,
                    &tartan_forge::ci::registry::grant_secret(attempt_id, &slot.lease_token),
                )
        });
        return if valid {
            Ok(())
        } else {
            Err(RegistryError::unauthorized(
                "this CI grant is not valid or its attempt has ended",
            ))
        };
    }
    if secret.starts_with(crate::mcp_oauth::API_PREFIX) {
        return match crate::mcp_oauth::principal(state, &secret).await {
            Ok(_) => Ok(()),
            Err(crate::ApiError::Unavailable(error)) => Err(error.into()),
            Err(_) => Err(RegistryError::unauthorized(
                "this Tartan OAuth token is not valid",
            )),
        };
    }
    if secret.starts_with("tartan_oauth_") {
        // Validate MCP Git tokens through `mcp_oauth::git`, which verifies the token and its
        // backing session before checking the repository restriction (`Forbidden` proves the token
        // is valid; `Unauthorized`/`NotFound` means invalid or MCP disabled).
        return match crate::mcp_oauth::git(state, &secret, &NodePath::root(), "", false).await {
            Ok(_) | Err(crate::ApiError::Forbidden(_)) => Ok(()),
            Err(crate::ApiError::Unavailable(error)) => Err(error.into()),
            Err(_) => Err(RegistryError::unauthorized(
                "this Tartan OAuth token is not valid",
            )),
        };
    }
    match state.access.bearer_principal(&state.client, &secret).await {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(RegistryError::unauthorized(
            "this Tartan credential is not valid",
        )),
        Err(error) => Err(error.into()),
    }
}

fn oci_op(route: &Route<'_>, method: &Method) -> &'static str {
    match (route, method) {
        (Route::Tags(_), &Method::GET) => "tags_list",
        (Route::Manifest(_, _), &Method::GET) => "manifest_get",
        (Route::Manifest(_, _), &Method::HEAD) => "manifest_head",
        (Route::Manifest(_, _), &Method::PUT) => "manifest_put",
        (Route::Blob(_, _), &Method::GET) => "blob_get",
        (Route::Blob(_, _), &Method::HEAD) => "blob_head",
        (Route::Upload(_, None), &Method::POST) => "upload_start",
        (Route::Upload(_, Some(_)), &Method::PATCH) => "upload_patch",
        (Route::Upload(_, Some(_)), &Method::PUT) => "upload_complete",
        (Route::Upload(_, Some(_)), &Method::GET) => "upload_status",
        (Route::Upload(_, Some(_)), &Method::DELETE) => "upload_cancel",
        _ => "unsupported",
    }
}

/// Serves an image resource.
pub(crate) async fn serve(
    state: &GatewayState,
    route: Route<'_>,
    request: Request,
) -> Result<Response, RegistryError> {
    let op = oci_op(&route, &request.method);
    let span = tracing::info_span!(
        "oci.request",
        op,
        image = route.name(),
        http.request.method = %request.method,
        outcome = tracing::field::Empty,
        otel.status_code = tracing::field::Empty,
    );
    let result = serve_inner(state, route, request)
        .instrument(span.clone())
        .await;
    let outcome = if result.is_ok() { "ok" } else { "error" };
    span.record("outcome", outcome);
    if result.is_err() {
        span.record("otel.status_code", "ERROR");
    }
    tartan_telemetry::metrics().record_oci_request(op, outcome);
    result
}

async fn serve_inner(
    state: &GatewayState,
    route: Route<'_>,
    request: Request,
) -> Result<Response, RegistryError> {
    check_name(route.name())?;
    let image = image(state, route.name()).await?;
    let method = request.method.clone();
    let pull = method == Method::GET || method == Method::HEAD;
    match route {
        Route::Tags(_) if method == Method::GET => {
            authorize(state, &request.headers, &image, false).await?;
            let tags = repo_handle(&state.client, &image.repo.id, image.repo.pool.clone())?
                .send(ListOciTags {
                    name: image.name.clone(),
                })
                .await?;
            let page = TagPage {
                n: request.query.get("n").and_then(|n| n.parse().ok()),
                last: request.query.get("last").cloned(),
            };
            tag_list(&image.full, tags, page)
        }
        Route::Manifest(_, reference) if pull => {
            authorize(state, &request.headers, &image, false).await?;
            get_manifest(state, &image, reference, method == Method::HEAD).await
        }
        Route::Manifest(_, reference) if method == Method::PUT => {
            let pusher = authorize(state, &request.headers, &image, true)
                .await?
                .context("a push has an account")?;
            put_manifest(state, &image, reference, &pusher, request).await
        }
        Route::Blob(_, digest) if pull => {
            authorize(state, &request.headers, &image, false).await?;
            check_digest(digest)?;
            if !holds(state, &image, digest).await? {
                return Err(blob_unknown(digest));
            }
            blob_response(&state.registry, digest, method == Method::HEAD).await
        }
        Route::Upload(_, None) if method == Method::POST => {
            let pusher = authorize(state, &request.headers, &image, true)
                .await?
                .context("a push has an account")?;
            start_upload(state, image, pusher, request).await
        }
        Route::Upload(_, Some(id)) => {
            let pusher = authorize(state, &request.headers, &image, true)
                .await?
                .context("a push has an account")?;
            continue_upload(state, &image, &pusher, id, request).await
        }
        _ => Err(RegistryError::new(
            StatusCode::METHOD_NOT_ALLOWED,
            "UNSUPPORTED",
            format!("{method} is not supported here"),
        )),
    }
}

fn blob_unknown(digest: &str) -> RegistryError {
    RegistryError::new(
        StatusCode::NOT_FOUND,
        "BLOB_UNKNOWN",
        format!("blob {digest} is not known"),
    )
}

fn check_digest(digest: &str) -> Result<(), RegistryError> {
    if DIGEST.is_match(digest) {
        Ok(())
    } else {
        Err(RegistryError::new(
            StatusCode::BAD_REQUEST,
            "DIGEST_INVALID",
            format!("{digest:?} is not a sha256 digest"),
        ))
    }
}

/// Whether `image` holds `digest` as a blob or a manifest.
async fn holds(state: &GatewayState, image: &Image, digest: &str) -> Result<bool, RegistryError> {
    Ok(
        repo_handle(&state.client, &image.repo.id, image.repo.pool.clone())?
            .send(OciBlobQuery {
                name: image.name.clone(),
                digest: digest.to_owned(),
            })
            .await?,
    )
}

/// Records that `image` holds blob `digest`.
async fn record_blob(
    state: &GatewayState,
    image: &Image,
    digest: &str,
) -> Result<(), RegistryError> {
    repo_handle(&state.client, &image.repo.id, image.repo.pool.clone())?
        .send(RecordOciBlob {
            name: image.name.clone(),
            digest: digest.to_owned(),
        })
        .await?;
    Ok(())
}

async fn get_manifest(
    state: &GatewayState,
    image: &Image,
    reference: &str,
    head: bool,
) -> Result<Response, RegistryError> {
    let unknown = || {
        RegistryError::new(
            StatusCode::NOT_FOUND,
            "MANIFEST_UNKNOWN",
            format!("{}:{reference} is not known", image.full),
        )
    };
    if !reference.starts_with("sha256:") && !valid_tag(reference) {
        return Err(RegistryError::new(
            StatusCode::BAD_REQUEST,
            "MANIFEST_INVALID",
            format!("{reference:?} is neither a tag nor a digest"),
        ));
    }
    let digest = repo_handle(&state.client, &image.repo.id, image.repo.pool.clone())?
        .send(ResolveOciManifest {
            name: image.name.clone(),
            reference: reference.to_owned(),
        })
        .await?
        .ok_or_else(unknown)?;
    let bytes = state.registry.blob(&digest).await?.ok_or_else(unknown)?;
    manifest_response(bytes, &digest, head)
}

/// What a pushed manifest is and names.
#[derive(Debug, PartialEq, Eq)]
struct ManifestFacts {
    media_type: String,
    artifact_type: Option<String>,
    subject: Option<String>,
    blobs: Vec<String>,
    manifests: Vec<String>,
    annotations: BTreeMap<String, String>,
}

fn manifest_invalid(message: impl Into<String>) -> RegistryError {
    RegistryError::new(StatusCode::BAD_REQUEST, "MANIFEST_INVALID", message)
}

/// Reads a pushed manifest: its media type (from its `mediaType`, else `content_type`), the
/// blobs or manifests it names, its subject, artifact type and annotations.
fn manifest_facts(
    bytes: &[u8],
    content_type: Option<&str>,
) -> Result<ManifestFacts, RegistryError> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| manifest_invalid("the manifest is not JSON"))?;
    let declared = value["mediaType"].as_str();
    let content_type = content_type.map(|c| c.split(';').next().unwrap_or(c).trim());
    if let (Some(declared), Some(content_type)) = (declared, content_type)
        && declared != content_type
    {
        return Err(manifest_invalid(format!(
            "the manifest's mediaType {declared} is not its Content-Type {content_type}"
        )));
    }
    let media_type = declared
        .or(content_type)
        .ok_or_else(|| manifest_invalid("the manifest has no media type"))?;
    if !MANIFEST_TYPES.contains(&media_type) {
        return Err(manifest_invalid(format!(
            "{media_type} is not a manifest type the registry accepts"
        )));
    }
    let digest_at = |item: &serde_json::Value| -> Result<String, RegistryError> {
        let digest = item["digest"]
            .as_str()
            .ok_or_else(|| manifest_invalid("a descriptor has no digest"))?;
        check_digest(digest)
            .map_err(|_| manifest_invalid(format!("{digest:?} is not a sha256 digest")))?;
        Ok(digest.to_owned())
    };
    let index = media_type.ends_with("index.v1+json") || media_type.ends_with("list.v2+json");
    let mut blobs = Vec::new();
    let mut manifests = Vec::new();
    if index {
        for item in value["manifests"].as_array().into_iter().flatten() {
            manifests.push(digest_at(item)?);
        }
    } else {
        let config = &value["config"];
        if !config.is_object() {
            return Err(manifest_invalid("the manifest has no config"));
        }
        blobs.push(digest_at(config)?);
        for layer in value["layers"].as_array().into_iter().flatten() {
            blobs.push(digest_at(layer)?);
        }
    }
    let subject = match &value["subject"] {
        serde_json::Value::Null => None,
        subject => Some(digest_at(subject)?),
    };
    let artifact_type = value["artifactType"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| {
            value["config"]["mediaType"]
                .as_str()
                .filter(|t| {
                    !matches!(
                        *t,
                        "application/vnd.oci.image.config.v1+json"
                            | "application/vnd.docker.container.image.v1+json"
                    )
                })
                .map(str::to_owned)
        });
    let annotations = value["annotations"]
        .as_object()
        .map(|map| {
            map.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    Ok(ManifestFacts {
        media_type: media_type.to_owned(),
        artifact_type,
        subject,
        blobs,
        manifests,
        annotations,
    })
}

/// Reads at most `max` bytes of `body`, else `None`.
async fn read_body(body: Body, max: usize) -> Result<Option<Bytes>, RegistryError> {
    let mut stream = body.into_data_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| {
            RegistryError::new(
                StatusCode::BAD_REQUEST,
                "BLOB_UPLOAD_INVALID",
                error.to_string(),
            )
        })?;
        if bytes.len() + chunk.len() > max {
            return Ok(None);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(Some(Bytes::from(bytes)))
}

async fn put_manifest(
    state: &GatewayState,
    image: &Image,
    reference: &str,
    pusher: &str,
    request: Request,
) -> Result<Response, RegistryError> {
    let tag = if reference.starts_with("sha256:") {
        check_digest(reference)?;
        None
    } else if valid_tag(reference) {
        Some(reference.to_owned())
    } else {
        return Err(RegistryError::new(
            StatusCode::BAD_REQUEST,
            "TAG_INVALID",
            format!("{reference:?} is not a tag"),
        ));
    };
    let content_type = request
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let bytes = read_body(request.body, MANIFEST_MAX)
        .await?
        .ok_or_else(|| {
            RegistryError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "SIZE_INVALID",
                format!("a manifest may be at most {MANIFEST_MAX} bytes"),
            )
        })?;
    let digest = digest_of(&bytes);
    if tag.is_none() && digest != reference {
        return Err(RegistryError::new(
            StatusCode::BAD_REQUEST,
            "DIGEST_INVALID",
            format!("the manifest's digest is {digest}, not {reference}"),
        ));
    }
    let facts = manifest_facts(&bytes, content_type.as_deref())?;
    let size = bytes.len() as u64;
    state.registry.put_blob(&digest, bytes).await?;
    let reply = repo_handle(&state.client, &image.repo.id, image.repo.pool.clone())?
        .send(PutOciManifest {
            name: image.name.clone(),
            digest: digest.clone(),
            media_type: facts.media_type,
            artifact_type: facts.artifact_type,
            subject: facts.subject.clone(),
            size,
            blobs: facts.blobs,
            manifests: facts.manifests,
            annotations: facts.annotations,
            tag,
            pusher: pusher.to_owned(),
        })
        .await?;
    if reply == PutOciManifestReply::Protected {
        return Err(RegistryError::denied(format!(
            "{} has a release tag, so only CI may tag it",
            image.full
        )));
    }
    if let PutOciManifestReply::Missing(missing) = reply {
        return Err(RegistryError::new(
            StatusCode::BAD_REQUEST,
            "MANIFEST_BLOB_UNKNOWN",
            format!(
                "{} does not hold {}; push them first",
                image.full,
                missing.join(", ")
            ),
        ));
    }
    let mut headers = HeaderMap::new();
    insert(
        &mut headers,
        header::LOCATION.as_str(),
        &format!("/v2/{}/manifests/{digest}", image.full),
    );
    insert(&mut headers, DIGEST_HEADER, &digest);
    if let Some(subject) = &facts.subject {
        insert(&mut headers, "oci-subject", subject);
    }
    Ok((StatusCode::CREATED, headers, Body::empty()).into_response())
}

/// Where an upload's bytes go until it completes.
enum Sink {
    /// Buffered in memory.
    Buffer(Vec<u8>),
    /// Streaming to the upload's path.
    Multipart(WriteMultipart),
    /// Whole at the upload's path.
    Stored,
    /// Aborted, or the store lost it.
    Lost,
}

/// A blob upload in progress.
pub(crate) struct Upload {
    /// The full image name it was started for.
    image: String,
    /// The account that started it.
    pusher: String,
    started: Instant,
    /// Where a large upload streams to: `registry/uploads/<id>`, or its digest's path.
    path: Path,
    hasher: Sha256,
    size: u64,
    sink: Sink,
    /// Whether some of it came before the request that names its digest.
    chunked: bool,
}

/// Error writing a chunk into an [`Upload`].
enum UploadWriteError {
    TooLarge(String),
    Store(anyhow::Error),
}

impl Upload {
    fn new(image: &str, pusher: &str, id: &str) -> Self {
        Self {
            image: image.to_owned(),
            pusher: pusher.to_owned(),
            started: Instant::now(),
            path: Path::from(format!("registry/uploads/{id}")),
            hasher: Sha256::new(),
            size: 0,
            sink: Sink::Buffer(Vec::new()),
            chunked: false,
        }
    }

    /// Adds `chunk` to the upload.
    async fn write(
        &mut self,
        store: &Arc<dyn ObjectStore>,
        chunk: Bytes,
    ) -> std::result::Result<(), UploadWriteError> {
        let next_size = self.size.saturating_add(chunk.len() as u64);
        if next_size > BLOB_MAX {
            return Err(UploadWriteError::TooLarge(format!(
                "a blob may be at most {BLOB_MAX} bytes"
            )));
        }
        self.hasher.update(&chunk);
        self.size = next_size;
        if let Sink::Buffer(buffer) = &mut self.sink {
            if buffer.len() + chunk.len() <= BUFFER_MAX {
                buffer.extend_from_slice(&chunk);
                return Ok(());
            }
            let upload = store
                .put_multipart(&self.path)
                .await
                .with_context(|| format!("start {}", self.path))
                .map_err(UploadWriteError::Store)?;
            let mut writer = WriteMultipart::new(upload);
            writer.write(buffer);
            self.sink = Sink::Multipart(writer);
        }
        if let Sink::Multipart(writer) = &mut self.sink {
            writer
                .wait_for_capacity(PART_CONCURRENCY)
                .await
                .with_context(|| format!("write {}", self.path))
                .map_err(UploadWriteError::Store)?;
            writer.write(&chunk);
            return Ok(());
        }
        Err(UploadWriteError::Store(anyhow!(
            "{} takes no more content",
            self.path
        )))
    }

    /// The digest of what was written so far.
    fn digest(&self) -> String {
        format!("sha256:{}", hex::encode(self.hasher.clone().finalize()))
    }

    /// Adds `body`, the rest of blob `digest`, and stores the blob. After a failure in the store
    /// the same request can be sent again, unless the upload is [`Sink::Lost`].
    async fn finish(
        &mut self,
        store: &Arc<dyn ObjectStore>,
        digest: &str,
        body: Body,
    ) -> Result<(), RegistryError> {
        if !self.chunked {
            // The request holds the whole blob, so one sent again starts over.
            self.abort(store).await;
            self.path = RegistryStore::blob_path(digest).context("a sha256 digest")?;
            self.hasher = Sha256::new();
            self.size = 0;
            self.sink = Sink::Buffer(Vec::new());
        }
        // A request sent again finds its content already here.
        if self.digest() != digest
            && let Err(error) = write_body(store, self, body).await
        {
            self.abort(store).await;
            return Err(error);
        }
        self.complete(store, digest).await
    }

    /// Stores the upload as blob `digest`, which it must have.
    async fn complete(
        &mut self,
        store: &Arc<dyn ObjectStore>,
        digest: &str,
    ) -> Result<(), RegistryError> {
        if self.digest() != digest {
            self.abort(store).await;
            return Err(RegistryError::new(
                StatusCode::BAD_REQUEST,
                "DIGEST_INVALID",
                format!("the upload's digest is not {digest}"),
            ));
        }
        let target = RegistryStore::blob_path(digest).context("a sha256 digest")?;
        if let Sink::Buffer(buffer) = &self.sink {
            store
                .put(&target, PutPayload::from(buffer.clone()))
                .await
                .with_context(|| format!("store {target}"))?;
            return Ok(());
        }
        match std::mem::replace(&mut self.sink, Sink::Lost) {
            Sink::Multipart(writer) => {
                writer
                    .finish()
                    .await
                    .with_context(|| format!("finish {}", self.path))?;
                self.sink = Sink::Stored;
            }
            Sink::Stored => self.sink = Sink::Stored,
            Sink::Buffer(_) | Sink::Lost => {
                return Err(anyhow!("the store lost {}", self.path).into());
            }
        }
        if self.path != target {
            copy_object(store, &self.path, &target, self.size)
                .await
                .with_context(|| format!("copy {} to {target}", self.path))?;
            let copied = std::mem::replace(&mut self.path, target);
            if let Err(error) = store.delete(&copied).await {
                tracing::warn!(path = %copied, error = %error, "could not delete a finished upload");
            }
        }
        Ok(())
    }

    /// Whether its last request can be sent again after it failed.
    fn can_retry(&self) -> bool {
        !self.chunked || !matches!(self.sink, Sink::Lost)
    }

    /// Drops what the upload stored, except a finished blob.
    async fn abort(&mut self, store: &Arc<dyn ObjectStore>) {
        let dropped = match std::mem::replace(&mut self.sink, Sink::Lost) {
            Sink::Multipart(writer) => writer.abort().await,
            Sink::Stored if self.path.as_ref().starts_with("registry/uploads/") => {
                store.delete(&self.path).await
            }
            Sink::Buffer(_) | Sink::Stored | Sink::Lost => Ok(()),
        };
        if let Err(error) = dropped {
            tracing::warn!(path = %self.path, error = %error, "could not abort an upload");
        }
    }
}

/// Copies the `size` bytes at `from` to `to`. A large object goes through the gateway in parts,
/// each a short request of its own.
async fn copy_object(
    store: &Arc<dyn ObjectStore>,
    from: &Path,
    to: &Path,
    size: u64,
) -> Result<()> {
    if size <= STORE_COPY_MAX {
        store.copy(from, to).await?;
        return Ok(());
    }
    let mut writer = WriteMultipart::new_with_chunk_size(
        store.put_multipart(to).await?,
        usize::try_from(COPY_PART)?,
    );
    let mut parts = futures_util::stream::iter((0..size).step_by(usize::try_from(COPY_PART)?))
        .map(|start| store.get_range(from, start..(start + COPY_PART).min(size)))
        .buffered(PART_CONCURRENCY);
    while let Some(part) = parts.next().await {
        let ready = match part {
            Ok(part) => writer
                .wait_for_capacity(PART_CONCURRENCY)
                .await
                .map(|()| part),
            Err(error) => Err(error),
        };
        match ready {
            Ok(part) => writer.put(part),
            Err(error) => {
                if let Err(abort) = writer.abort().await {
                    tracing::warn!(path = %to, error = %abort, "could not abort a copy");
                }
                return Err(error.into());
            }
        }
    }
    writer.finish().await?;
    Ok(())
}

/// One upload session; `None` once it is completed or cancelled.
type Session = Arc<tokio::sync::Mutex<Option<Upload>>>;

/// The upload sessions of one gateway, by id, with a hard cap on concurrent sessions.
#[derive(Clone)]
pub(crate) struct Uploads {
    sessions: Arc<Mutex<HashMap<String, Session>>>,
    max_sessions: usize,
}

impl Default for Uploads {
    fn default() -> Self {
        Self::with_max_sessions(MAX_UPLOAD_SESSIONS)
    }
}

impl Uploads {
    pub(crate) fn with_max_sessions(max_sessions: usize) -> Self {
        Self {
            sessions: Arc::default(),
            max_sessions: max_sessions.max(1),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Session>> {
        self.sessions.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Removes expired upload sessions and returns their [`Upload`] handles so any in-progress S3
    /// multipart uploads can be aborted.
    fn take_expired(sessions: &mut HashMap<String, Session>) -> Vec<Upload> {
        let mut expired_ids = Vec::new();
        let mut expired_uploads = Vec::new();
        for (id, session) in sessions.iter() {
            if let Ok(mut guard) = session.try_lock() {
                let stale = guard
                    .as_ref()
                    .is_none_or(|upload| upload.started.elapsed() >= UPLOAD_TTL);
                if stale {
                    expired_ids.push(id.clone());
                    if let Some(upload) = guard.take() {
                        expired_uploads.push(upload);
                    }
                }
            }
        }
        for id in expired_ids {
            sessions.remove(&id);
        }
        expired_uploads
    }

    /// Opens a session for `image`, aborting expired sessions and refusing new ones past capacity.
    async fn open(
        &self,
        store: &Arc<dyn ObjectStore>,
        image: &str,
        pusher: &str,
    ) -> Result<(String, Session), RegistryError> {
        let mut bytes = [0_u8; 16];
        getrandom::fill(&mut bytes)
            .map_err(|error| anyhow::anyhow!("could not generate upload session id: {error}"))?;
        let id = hex::encode(bytes);
        let upload = Upload::new(image, pusher, &id);
        let session = Arc::new(tokio::sync::Mutex::new(Some(upload)));
        let (expired, inserted) = {
            let mut sessions = self.lock();
            let expired = Self::take_expired(&mut sessions);
            if sessions.len() >= self.max_sessions {
                (expired, false)
            } else {
                sessions.insert(id.clone(), session.clone());
                (expired, true)
            }
        };
        for mut stale in expired {
            stale.abort(store).await;
        }
        if !inserted {
            return Err(RegistryError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "TOOMANYREQUESTS",
                "too many concurrent blob uploads; try again shortly",
            ));
        }
        Ok((id, session))
    }

    fn get(&self, id: &str) -> Option<Session> {
        self.lock().get(id).cloned()
    }

    fn remove(&self, id: &str) {
        self.lock().remove(id);
    }
}

fn upload_unknown(id: &str) -> RegistryError {
    RegistryError::new(
        StatusCode::NOT_FOUND,
        "BLOB_UPLOAD_UNKNOWN",
        format!("upload {id} is not known; start it again"),
    )
}

/// The `202 Accepted` for an open session.
fn upload_accepted(image: &str, id: &str, size: u64) -> Response {
    let mut headers = HeaderMap::new();
    insert(
        &mut headers,
        header::LOCATION.as_str(),
        &format!("/v2/{image}/blobs/uploads/{id}"),
    );
    insert(&mut headers, "docker-upload-uuid", id);
    // `Range` is inclusive; an empty upload reports `0-0`, as other registries do.
    insert(
        &mut headers,
        header::RANGE.as_str(),
        &format!("0-{}", size.saturating_sub(1)),
    );
    insert(&mut headers, header::CONTENT_LENGTH.as_str(), "0");
    (StatusCode::ACCEPTED, headers, Body::empty()).into_response()
}

/// The `201 Created` for a stored blob.
fn blob_created(image: &str, digest: &str) -> Response {
    let mut headers = HeaderMap::new();
    insert(
        &mut headers,
        header::LOCATION.as_str(),
        &format!("/v2/{image}/blobs/{digest}"),
    );
    insert(&mut headers, DIGEST_HEADER, digest);
    insert(&mut headers, header::CONTENT_LENGTH.as_str(), "0");
    (StatusCode::CREATED, headers, Body::empty()).into_response()
}

/// Writes `body` to `upload`.
async fn write_body(
    store: &Arc<dyn ObjectStore>,
    upload: &mut Upload,
    body: Body,
) -> Result<(), RegistryError> {
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| {
            RegistryError::new(
                StatusCode::BAD_REQUEST,
                "BLOB_UPLOAD_INVALID",
                error.to_string(),
            )
        })?;
        upload
            .write(store, chunk)
            .await
            .map_err(|error| match error {
                UploadWriteError::TooLarge(message) => {
                    RegistryError::new(StatusCode::PAYLOAD_TOO_LARGE, "SIZE_INVALID", message)
                }
                UploadWriteError::Store(error) => error.into(),
            })?;
    }
    Ok(())
}

/// `POST /v2/<name>/blobs/uploads/`: a mount, a whole upload with `?digest=`, or a session.
async fn start_upload(
    state: &GatewayState,
    image: Image,
    pusher: String,
    request: Request,
) -> Result<Response, RegistryError> {
    if let Some(digest) = request.query.get("mount") {
        check_digest(digest)?;
        if let Some(from) = request.query.get("from")
            && mount(state, &request.headers, from, digest).await?
        {
            record_blob(state, &image, digest).await?;
            return Ok(blob_created(&image.full, digest));
        }
    }
    let store = state.registry.objects();
    let (id, session) = state
        .registry
        .uploads
        .open(&store, &image.full, &pusher)
        .await?;
    if let Some(digest) = request.query.get("digest").cloned() {
        if let Err(error) = check_digest(&digest) {
            state.registry.uploads.remove(&id);
            return Err(error);
        }
        state.registry.uploads.remove(&id);
        let mut upload = session
            .lock()
            .await
            .take()
            .ok_or_else(|| upload_unknown(&id))?;
        upload.finish(&store, &digest, request.body).await?;
        record_blob(state, &image, &digest).await?;
        return Ok(blob_created(&image.full, &digest));
    }
    Ok(upload_accepted(&image.full, &id, 0))
}

/// Whether blob `digest` can be mounted from image `from`: the caller may pull it and it holds
/// the blob.
async fn mount(
    state: &GatewayState,
    headers: &HeaderMap,
    from: &str,
    digest: &str,
) -> Result<bool, RegistryError> {
    if check_name(from).is_err() || crate::registry::is_module_name(from) {
        return Ok(false);
    }
    let Ok(source) = image(state, from).await else {
        return Ok(false);
    };
    if authorize(state, headers, &source, false).await.is_err() {
        return Ok(false);
    }
    holds(state, &source, digest).await
}

/// `GET`, `PATCH`, `PUT` and `DELETE` on an upload session.
async fn continue_upload(
    state: &GatewayState,
    image: &Image,
    pusher: &str,
    id: &str,
    request: Request,
) -> Result<Response, RegistryError> {
    let session = state
        .registry
        .uploads
        .get(id)
        .ok_or_else(|| upload_unknown(id))?;
    let mut guard = session.lock().await;
    let upload = guard.as_mut().ok_or_else(|| upload_unknown(id))?;
    if upload.image != image.full || upload.pusher != pusher {
        return Err(upload_unknown(id));
    }
    let store = state.registry.objects();
    match request.method {
        Method::GET => {
            let mut response = upload_accepted(&image.full, id, upload.size);
            *response.status_mut() = StatusCode::NO_CONTENT;
            Ok(response)
        }
        Method::PATCH => {
            if let Some(range) = request.headers.get(header::CONTENT_RANGE) {
                let start = range
                    .to_str()
                    .ok()
                    .and_then(|r| r.split('-').next())
                    .and_then(|s| s.trim().parse::<u64>().ok());
                if start != Some(upload.size) {
                    let mut response = upload_accepted(&image.full, id, upload.size);
                    *response.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
                    return Ok(response);
                }
            }
            upload.chunked = true;
            if let Err(error) = write_body(&store, upload, request.body).await {
                state.registry.uploads.remove(id);
                if let Some(mut upload) = guard.take() {
                    upload.abort(&store).await;
                }
                return Err(error);
            }
            Ok(upload_accepted(&image.full, id, upload.size))
        }
        Method::PUT => {
            let digest = request.query.get("digest").cloned().ok_or_else(|| {
                RegistryError::new(
                    StatusCode::BAD_REQUEST,
                    "DIGEST_INVALID",
                    "completing an upload needs ?digest=",
                )
            })?;
            check_digest(&digest)?;
            if let Err(error) = upload.finish(&store, &digest, request.body).await {
                // The session stays for a client that sends the request again.
                if !upload.can_retry() {
                    state.registry.uploads.remove(id);
                    *guard = None;
                }
                return Err(error);
            }
            record_blob(state, image, &digest).await?;
            state.registry.uploads.remove(id);
            *guard = None;
            Ok(blob_created(&image.full, &digest))
        }
        Method::DELETE => {
            state.registry.uploads.remove(id);
            if let Some(mut upload) = guard.take() {
                upload.abort(&store).await;
            }
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        method => Err(RegistryError::new(
            StatusCode::METHOD_NOT_ALLOWED,
            "UNSUPPORTED",
            format!("{method} is not supported on an upload"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use object_store::memory::InMemory;

    use super::*;

    fn upload(id: &str) -> Upload {
        Upload::new("acme/api", "acct_a", id)
    }

    #[tokio::test]
    async fn small_uploads_are_buffered_and_stored_by_digest() {
        let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
        let mut up = upload("a");
        up.write(&store, Bytes::from_static(b"hello "))
            .await
            .ok()
            .expect("write");
        up.write(&store, Bytes::from_static(b"world"))
            .await
            .ok()
            .expect("write");
        let digest = digest_of(b"hello world");
        assert_eq!(up.digest(), digest);
        up.complete(&store, &digest).await.expect("complete");
        let path = RegistryStore::blob_path(&digest).expect("path");
        let stored = store
            .get(&path)
            .await
            .expect("stored")
            .bytes()
            .await
            .expect("bytes");
        assert_eq!(&stored[..], b"hello world");
    }

    #[tokio::test]
    async fn large_uploads_stream_through_a_multipart_upload() {
        let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
        let mut up = upload("b");
        let chunk = Bytes::from(vec![7_u8; 3 * 1024 * 1024]);
        let mut whole = Vec::new();
        for _ in 0..4 {
            up.write(&store, chunk.clone()).await.ok().expect("write");
            whole.extend_from_slice(&chunk);
        }
        assert!(matches!(up.sink, Sink::Multipart(_)));
        let digest = digest_of(&whole);
        up.complete(&store, &digest).await.expect("complete");
        let path = RegistryStore::blob_path(&digest).expect("path");
        let stored = store
            .get(&path)
            .await
            .expect("stored")
            .bytes()
            .await
            .expect("bytes");
        assert_eq!(stored.len(), whole.len());
        assert!(
            store.head(&Path::from("registry/uploads/b")).await.is_err(),
            "the upload's own object is removed"
        );
    }

    /// A store like R2 behind a client with a deadline: it can't copy an object over
    /// [`STORE_COPY_MAX`] in one request, and answers no more than `reads` ranges.
    #[derive(Debug)]
    struct SlowCopies {
        inner: InMemory,
        copies: AtomicUsize,
        reads: AtomicUsize,
    }

    impl SlowCopies {
        fn new(copies: usize, reads: usize) -> Arc<Self> {
            Arc::new(Self {
                inner: InMemory::new(),
                copies: AtomicUsize::new(copies),
                reads: AtomicUsize::new(reads),
            })
        }

        fn spend(left: &AtomicUsize) -> object_store::Result<()> {
            left.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                .map(drop)
                .map_err(|_| object_store::Error::Generic {
                    store: "SlowCopies",
                    source: "operation timed out".into(),
                })
        }
    }

    impl std::fmt::Display for SlowCopies {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "SlowCopies({})", self.inner)
        }
    }

    #[async_trait::async_trait]
    impl ObjectStore for SlowCopies {
        async fn put_opts(
            &self,
            location: &Path,
            payload: PutPayload,
            opts: object_store::PutOptions,
        ) -> object_store::Result<object_store::PutResult> {
            self.inner.put_opts(location, payload, opts).await
        }

        async fn put_multipart_opts(
            &self,
            location: &Path,
            opts: object_store::PutMultipartOptions,
        ) -> object_store::Result<Box<dyn object_store::MultipartUpload>> {
            self.inner.put_multipart_opts(location, opts).await
        }

        async fn get_opts(
            &self,
            location: &Path,
            options: object_store::GetOptions,
        ) -> object_store::Result<object_store::GetResult> {
            if options.range.is_some() {
                Self::spend(&self.reads)?;
            }
            self.inner.get_opts(location, options).await
        }

        fn delete_stream(
            &self,
            locations: futures_util::stream::BoxStream<'static, object_store::Result<Path>>,
        ) -> futures_util::stream::BoxStream<'static, object_store::Result<Path>> {
            self.inner.delete_stream(locations)
        }

        fn list(
            &self,
            prefix: Option<&Path>,
        ) -> futures_util::stream::BoxStream<'static, object_store::Result<object_store::ObjectMeta>>
        {
            self.inner.list(prefix)
        }

        async fn list_with_delimiter(
            &self,
            prefix: Option<&Path>,
        ) -> object_store::Result<object_store::ListResult> {
            self.inner.list_with_delimiter(prefix).await
        }

        async fn copy_opts(
            &self,
            from: &Path,
            to: &Path,
            options: object_store::CopyOptions,
        ) -> object_store::Result<()> {
            if self.inner.head(from).await?.size > STORE_COPY_MAX {
                return Self::spend(&AtomicUsize::new(0));
            }
            Self::spend(&self.copies)?;
            self.inner.copy_opts(from, to, options).await
        }
    }

    /// Content of `mib` MiB whose parts all differ.
    fn content(mib: usize) -> Bytes {
        (0..mib * 1024 * 1024 / 8)
            .flat_map(|n| (n as u64).to_le_bytes())
            .collect::<Vec<_>>()
            .into()
    }

    async fn stored(store: &Arc<dyn ObjectStore>, digest: &str) -> Option<Bytes> {
        let path = RegistryStore::blob_path(digest).expect("path");
        store.get(&path).await.ok()?.bytes().await.ok()
    }

    async fn leftovers(store: &Arc<dyn ObjectStore>) -> usize {
        store
            .list(Some(&Path::from("registry/uploads")))
            .count()
            .await
    }

    #[tokio::test]
    async fn a_large_upload_in_chunks_is_copied_in_parts_and_a_failed_copy_can_be_repeated() {
        let slow = SlowCopies::new(0, 3);
        let store: Arc<dyn ObjectStore> = slow.clone();
        let whole = content(67);
        let digest = digest_of(&whole);
        let mut up = upload("large");
        up.chunked = true;
        write_body(&store, &mut up, Body::from(whole.clone()))
            .await
            .expect("chunk");
        up.finish(&store, &digest, Body::empty())
            .await
            .expect_err("the store stops answering during the copy");
        assert!(up.can_retry());
        assert!(stored(&store, &digest).await.is_none(), "half a blob");

        slow.reads.store(usize::MAX, Ordering::SeqCst);
        up.finish(&store, &digest, Body::empty())
            .await
            .expect("the same request again");
        assert!(stored(&store, &digest).await.expect("stored") == whole);
        assert_eq!(leftovers(&store).await, 0);
        up.finish(&store, &digest, Body::empty())
            .await
            .expect("and once more, now that it is stored");
        assert!(stored(&store, &digest).await.expect("stored") == whole);
    }

    #[tokio::test]
    async fn a_last_chunk_sent_again_is_not_added_twice() {
        let slow = SlowCopies::new(0, 0);
        let store: Arc<dyn ObjectStore> = slow.clone();
        let whole = content(12);
        let digest = digest_of(&whole);
        let mut up = upload("last");
        up.chunked = true;
        write_body(&store, &mut up, Body::from(whole.slice(..9 << 20)))
            .await
            .expect("chunk");
        let last = whole.slice(9 << 20..);
        up.finish(&store, &digest, Body::from(last.clone()))
            .await
            .expect_err("the copy fails");
        assert!(up.can_retry());
        slow.copies.store(1, Ordering::SeqCst);
        up.finish(&store, &digest, Body::from(last))
            .await
            .expect("the same request again");
        assert!(stored(&store, &digest).await.expect("stored") == whole);
        assert_eq!(leftovers(&store).await, 0);
    }

    #[tokio::test]
    async fn a_blob_sent_whole_needs_no_copy_and_starts_over_when_sent_again() {
        let store: Arc<dyn ObjectStore> = SlowCopies::new(0, 0);
        let whole = content(20);
        let digest = digest_of(&whole);
        let mut up = upload("whole");
        let broken = futures_util::stream::iter([
            Ok(whole.slice(..15 << 20)),
            Err(std::io::Error::other("connection reset")),
        ]);
        up.finish(&store, &digest, Body::from_stream(broken))
            .await
            .expect_err("the connection breaks");
        assert!(up.can_retry());
        assert!(stored(&store, &digest).await.is_none(), "half a blob");
        up.finish(&store, &digest, Body::from(whole.clone()))
            .await
            .expect("the same request again");
        assert!(stored(&store, &digest).await.expect("stored") == whole);
        assert_eq!(leftovers(&store).await, 0);
    }

    #[tokio::test]
    async fn an_upload_with_another_digest_is_refused() {
        let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
        let mut up = upload("c");
        up.write(&store, Bytes::from_static(b"x"))
            .await
            .ok()
            .expect("write");
        let wrong = digest_of(b"y");
        up.chunked = true;
        assert!(up.complete(&store, &wrong).await.is_err());
        assert!(!up.can_retry());
        let path = RegistryStore::blob_path(&wrong).expect("path");
        assert!(store.head(&path).await.is_err());
    }

    #[test]
    fn image_manifests_name_their_config_and_layers() {
        let config = digest_of(b"{}");
        let layer = digest_of(b"layer");
        let subject = digest_of(b"subject");
        let body = serde_json::json!({
            "schemaVersion": 2,
            "mediaType": "application/vnd.oci.image.manifest.v1+json",
            "config": {"mediaType": "application/vnd.cncf.helm.config.v1+json", "digest": config, "size": 2},
            "layers": [{"mediaType": "application/vnd.oci.image.layer.v1.tar+gzip", "digest": layer, "size": 5}],
            "subject": {"mediaType": "application/vnd.oci.image.manifest.v1+json", "digest": subject, "size": 1},
            "annotations": {"org.opencontainers.image.revision": "abc123"}
        });
        let facts = manifest_facts(&serde_json::to_vec(&body).expect("json"), None).expect("valid");
        assert_eq!(facts.blobs, vec![config, layer]);
        assert!(facts.manifests.is_empty());
        assert_eq!(facts.subject, Some(subject));
        assert_eq!(
            facts.artifact_type.as_deref(),
            Some("application/vnd.cncf.helm.config.v1+json")
        );
        assert_eq!(
            facts.annotations["org.opencontainers.image.revision"],
            "abc123"
        );
    }

    #[test]
    fn indexes_name_their_manifests() {
        let child = digest_of(b"child");
        let body = serde_json::json!({
            "schemaVersion": 2,
            "manifests": [{"mediaType": "application/vnd.oci.image.manifest.v1+json", "digest": child, "size": 1}]
        });
        let facts = manifest_facts(
            &serde_json::to_vec(&body).expect("json"),
            Some("application/vnd.oci.image.index.v1+json"),
        )
        .expect("valid");
        assert_eq!(facts.manifests, vec![child]);
        assert!(facts.blobs.is_empty());
        assert_eq!(facts.artifact_type, None);
    }

    #[test]
    fn manifests_must_be_a_known_type_and_agree_with_their_content_type() {
        let body = br#"{"schemaVersion":2,"mediaType":"application/vnd.oci.image.index.v1+json","manifests":[]}"#;
        assert!(manifest_facts(body, Some("application/vnd.oci.image.manifest.v1+json")).is_err());
        assert!(manifest_facts(br#"{"schemaVersion":2}"#, Some("text/html")).is_err());
        assert!(manifest_facts(br#"{"schemaVersion":2}"#, None).is_err());
        assert!(manifest_facts(b"not json", None).is_err());
        let bad_digest = br#"{"mediaType":"application/vnd.oci.image.manifest.v1+json","config":{"digest":"md5:00"},"layers":[]}"#;
        assert!(manifest_facts(bad_digest, None).is_err());
    }

    #[tokio::test]
    async fn sessions_are_kept_until_they_expire_and_capped() {
        let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
        let uploads = Uploads::with_max_sessions(2);
        let (id1, _) = uploads
            .open(&store, "acme/api", "acct_a")
            .await
            .expect("open 1");
        let (id2, _) = uploads
            .open(&store, "acme/api", "acct_a")
            .await
            .expect("open 2");
        assert!(uploads.get(&id1).is_some());
        assert!(uploads.get(&id2).is_some());
        let err = uploads
            .open(&store, "acme/api", "acct_a")
            .await
            .err()
            .expect("3rd session refused");
        assert_eq!(err.status(), StatusCode::TOO_MANY_REQUESTS);
        uploads.remove(&id1);
        assert!(uploads.get(&id1).is_none());
        let (id3, _) = uploads
            .open(&store, "acme/api", "acct_a")
            .await
            .expect("open 3");
        assert!(uploads.get(&id3).is_some());
    }

    #[tokio::test]
    async fn oversized_upload_returns_413_payload_too_large() {
        let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
        let mut up = upload("oversized");
        up.size = BLOB_MAX;
        let err = write_body(&store, &mut up, Body::from(Bytes::from_static(b"x")))
            .await
            .expect_err("must reject oversized chunk");
        assert_eq!(err.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(err.code(), "SIZE_INVALID");
    }
}
