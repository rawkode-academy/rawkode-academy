//! Files extensions keep in the forge's bucket, at `/-/<prefix>/<repository>/…`.
//!
//! An extension's manifest declares the addresses ([`tartan_extensions::files`]) and never sees
//! the bytes. The gateway checks who is asking, streams objects to the bucket while it hashes
//! them, and sends downloads to the bucket itself. No download runs the extension. A document is
//! shown to the extension's tool once, when it is stored, together with what the gateway measured
//! of the object it is about, and is signed here if the tool asks for that.
//!
//! Objects are named by digest and the first document stored at an address stays.
//!
//! An extension can also declare a separate task cache with
//! [`CacheRoutes`](tartan_extensions::files::CacheRoutes). Only authorized push jobs may
//! write to it. An [object](tartan_extensions::files::CacheEntry::Object) must match its
//! content digest. A [record](tartan_extensions::files::CacheEntry::Record) can be
//! replaced because its key identifies the task inputs. Both share one capacity. Each
//! writer evicts the oldest entries first. Concurrent uploads can briefly exceed the
//! configured limits.

mod cache;
mod intake;
mod kms;
mod signing;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Context;
use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use object_store::path::Path;
use object_store::signer::Signer as LinkSigner;
use object_store::{ObjectStore, ObjectStoreExt, PutMode, PutPayload};
use serde::Deserialize;
use serde_json::json;
use tartan_extensions::files::{Address, DocumentRoute, Files, ObjectRoute};
use tartan_forge::{
    CallReply, Caller, CallerKind, InstallationInfo, JobIdentity, ListInstallations, NodeInfo,
    NodeKind, NodePath, PlanQuery, repo_handle,
};
use tokio::sync::Semaphore;

use self::intake::{Facts, Target};
pub use self::kms::KmsSigner;
pub use self::signing::{KeyOwner, LocalSigner, PublicKey, Signature, Signer};
use crate::ApiError;
use crate::gateway::GatewayState;
use crate::git_proxy::{PUSH, Refusal};

/// How long a link into the bucket works: it is followed at once.
const LINK_TTL: Duration = Duration::from_secs(5 * 60);
/// How long a gateway goes on with what it last saw of a repository. A client asks for hundreds
/// of files in a row.
const SEEN_TTL: Duration = Duration::from_secs(10);
/// The most repositories a gateway remembers that of.
const SEEN_MAX: usize = 1024;
/// Objects one gateway takes in at once; more wait.
const MAX_UPLOADS: usize = 16;
/// What a tool writes where the signature goes.
const SIGNATURE: &str = "{signature}";
/// The largest message signed.
const MAX_MESSAGE: usize = 256 * 1024;

/// The files extensions keep.
#[derive(Clone)]
pub struct ExtensionFiles {
    store: Arc<dyn ObjectStore>,
    /// Signs links into the bucket, and what the store's paths start with there. Without it,
    /// downloads pass through the gateway.
    links: Option<(Arc<dyn LinkSigner>, String)>,
    signer: Option<Arc<dyn Signer>>,
    seen: Arc<Mutex<HashMap<String, (Instant, Seen)>>>,
    uploads: Arc<Semaphore>,
}

/// What a gateway saw of a repository.
#[derive(Clone)]
struct Seen {
    private: bool,
    /// Its installations that keep files.
    claims: Arc<Vec<Claim>>,
}

/// An installation that keeps files.
#[derive(Clone)]
struct Claim {
    installation: InstallationInfo,
    files: Files,
    /// The branches whose builds may store files.
    branches: Vec<String>,
    /// Retained bytes, if a volatile cache was explicitly configured.
    cache_limit: Option<u64>,
}

/// Why a request was not answered: a status and one line of text, which clients print.
#[derive(Debug)]
struct Failure {
    status: StatusCode,
    message: String,
}

impl Failure {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "not found")
    }
}

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        tracing::error!(error = %format!("{error:#}"), "an extension's file");
        Self::new(StatusCode::SERVICE_UNAVAILABLE, "temporarily unavailable")
    }
}

impl From<ApiError> for Failure {
    fn from(error: ApiError) -> Self {
        let status = error.into_response().status();
        Self::new(
            status,
            status.canonical_reason().unwrap_or("error").to_lowercase(),
        )
    }
}

impl From<Refusal> for Failure {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Challenge(message) => Self::new(StatusCode::UNAUTHORIZED, message),
            Refusal::Forbidden(message) => Self::new(StatusCode::FORBIDDEN, message),
            Refusal::Unknown => Self::not_found(),
            Refusal::Failed(response) => {
                let status = response.status();
                Self::new(status, status.canonical_reason().unwrap_or("error"))
            }
        }
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let mut response = text(
            self.status,
            "text/plain; charset=utf-8",
            self.message + "\n",
        );
        if self.status == StatusCode::UNAUTHORIZED {
            response.headers_mut().insert(
                header::WWW_AUTHENTICATE,
                HeaderValue::from_static("Basic realm=\"Tartan\""),
            );
        }
        response
    }
}

fn text(status: StatusCode, content_type: &str, body: impl Into<Body>) -> Response {
    let mut response = (status, body.into()).into_response();
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(content_type) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

impl ExtensionFiles {
    /// Files kept under `files/` in `store`.
    pub fn new(store: Arc<dyn ObjectStore>) -> Self {
        Self {
            store,
            links: None,
            signer: None,
            seen: Arc::default(),
            uploads: Arc::new(Semaphore::new(MAX_UPLOADS)),
        }
    }

    /// Sends downloads to the bucket with links `links` signs; the store's paths start with
    /// `prefix` there.
    pub fn with_links(mut self, links: Arc<dyn LinkSigner>, prefix: &str) -> Self {
        self.links = Some((links, prefix.to_owned()));
        self
    }

    /// Signs documents with `signer`. Without one, documents that need a signature are refused.
    pub fn with_signer(mut self, signer: Arc<dyn Signer>) -> Self {
        self.signer = Some(signer);
        self
    }

    /// A link to the object at `path` in the bucket, which works for a few minutes.
    async fn link(&self, path: &Path) -> anyhow::Result<String> {
        let (links, prefix) = self.links.as_ref().context("no links")?;
        let path = Path::from(format!("{prefix}/{path}"));
        let link = links.signed_url(Method::GET, &path, LINK_TTL).await;
        Ok(link.context("sign a link")?.into())
    }

    fn recall(&self, repo_id: &str) -> Option<Seen> {
        let seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let (at, found) = seen.get(repo_id)?;
        (at.elapsed() < SEEN_TTL).then(|| found.clone())
    }

    fn remember(&self, repo_id: &str, found: &Seen) {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if seen.len() >= SEEN_MAX {
            seen.retain(|_, (at, _)| at.elapsed() < SEEN_TTL);
        }
        if seen.len() < SEEN_MAX {
            seen.insert(repo_id.to_owned(), (Instant::now(), found.clone()));
        }
    }

    /// What `repo` is and which of its installations keep files.
    async fn look(&self, state: &GatewayState, repo: &NodeInfo) -> Result<Seen, Failure> {
        if let Some(seen) = self.recall(&repo.id) {
            return Ok(seen);
        }
        let private = crate::tree_routes::is_private(state, repo).await?;
        let handle =
            repo_handle(&state.client, &repo.id, repo.pool.clone()).context("the repository")?;
        let mut installations = handle
            .send(ListInstallations::default())
            .await
            .context("list installations")?;
        // Should two ever claim one prefix, it is always the same one that gets it.
        installations.sort_by(|a, b| a.extension_id.cmp(&b.extension_id));
        let mut claims = Vec::new();
        for installation in installations {
            let manifest =
                crate::extension_routes::installed_manifest(state, &installation).await?;
            let files = manifest.and_then(|manifest| Files::deserialize(&manifest["files"]).ok());
            let Some(files) = files else {
                continue;
            };
            let mut branches = Vec::new();
            let mut cache_limit = None;
            if files.builds.is_some() {
                let query = PlanQuery {
                    installation_id: installation.installation_id.clone(),
                };
                let planned = handle
                    .send(query)
                    .await
                    .context("an extension's settings")?;
                if let Some(entry) = planned {
                    let settings = serde_json::from_str(&entry.spec.config).context("settings")?;
                    branches = files.build_branches(&settings);
                    cache_limit = files
                        .cache
                        .as_ref()
                        .and_then(|cache| cache.limit(&settings));
                }
            }
            claims.push(Claim {
                installation,
                files,
                branches,
                cache_limit,
            });
        }
        let seen = Seen {
            private,
            claims: Arc::new(claims),
        };
        self.remember(&repo.id, &seen);
        Ok(seen)
    }
}

/// One request for one file.
struct Visit<'a> {
    state: &'a GatewayState,
    files: &'a ExtensionFiles,
    repo: &'a NodeInfo,
    claim: &'a Claim,
    /// The file's address below the repository's.
    path: &'a str,
}

/// Anything at `/-/<prefix>/…`; what no installation claims goes on to the web interface.
pub(crate) async fn serve(State(state): State<GatewayState>, request: Request) -> Response {
    let address = request.uri().path().to_owned();
    let reader = reads(request.method()).then(|| request.headers().clone());
    match find(&state, reader.as_ref(), &address).await {
        Ok(Some((repo, claim, path))) => {
            let visit = Visit {
                state: &state,
                files: &state.files,
                repo: &repo,
                claim: &claim,
                path: &path,
            };
            let answered = visit.answer(request).await;
            answered.unwrap_or_else(Failure::into_response)
        }
        Ok(None) => crate::gateway::fallback(State(state), request).await,
        Err(failure) => failure.into_response(),
    }
}

/// The repository and installation `address` is of, and the rest of it. `reader` are the headers
/// of a request that reads, which has to be allowed first; who may store a file is checked with
/// the file.
async fn find(
    state: &GatewayState,
    reader: Option<&HeaderMap>,
    address: &str,
) -> Result<Option<(NodeInfo, Claim, String)>, Failure> {
    let Some((prefix, rest)) = address
        .strip_prefix("/-/")
        .and_then(|rest| rest.split_once('/'))
    else {
        return Ok(None);
    };
    let Some((repo, path)) = repository(state, rest).await? else {
        return Ok(None);
    };
    let seen = state.files.look(state, &repo).await?;
    // Somebody who may not know of the repository learns nothing of what it keeps either.
    if let Some(headers) = reader
        && job(state, headers, (prefix, &repo)).is_none()
    {
        let person = crate::git_proxy::git_person(state, headers, &repo, None).await?;
        if person.is_none() && seen.private {
            return Err(Failure::new(
                StatusCode::UNAUTHORIZED,
                "sign in to read from this repository",
            ));
        }
    }
    let claim = seen
        .claims
        .iter()
        .find(|claim| claim.files.prefix == prefix);
    Ok(claim.map(|claim| (repo, claim.clone(), path.to_owned())))
}

/// The build a request is from: a job of `repo` that has a token of the forge for the address of the
/// repository's files under `prefix`.
fn job(
    state: &GatewayState,
    headers: &HeaderMap,
    (prefix, repo): (&str, &NodeInfo),
) -> Option<JobIdentity> {
    let signer = state.ci_job_signer.as_ref()?;
    let token = crate::git_proxy::presented_secret(headers)?;
    let origin = state.access.config.public_url.origin();
    let audience = format!("{origin}/-/{prefix}/{}", repo.path);
    let job = signer.job_of(&token, &audience)?;
    (job.repository_id == repo.id).then_some(job)
}

/// The shortest start of `rest` that is a repository, and what follows it.
async fn repository<'a>(
    state: &GatewayState,
    rest: &'a str,
) -> Result<Option<(NodeInfo, &'a str)>, Failure> {
    for (at, _) in rest.match_indices('/') {
        let Ok(path) = rest[..at].parse::<NodePath>() else {
            return Ok(None);
        };
        match state.tree.resolve(&state.client, &path).await? {
            Some(node) if node.kind == NodeKind::Repo => return Ok(Some((node, &rest[at + 1..]))),
            Some(_) => {}
            None => return Ok(None),
        }
    }
    Ok(None)
}

fn reads(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD)
}

impl Visit<'_> {
    async fn answer(&self, request: Request) -> Result<Response, Failure> {
        let address = self.claim.files.find(self.path);
        let head = request.method() == Method::HEAD;
        match (request.method(), address) {
            (_, None) => Err(Failure::not_found()),
            (&Method::GET | &Method::HEAD, Some(address)) => self.read(address, head).await,
            (&Method::PUT, Some(Address::Cache(entry))) => self.put_cache(entry, request).await,
            (&Method::PUT, Some(Address::Object(route, digest))) => {
                self.writer(request.headers()).await?;
                let _turn = self.files.uploads.acquire().await.context("a turn")?;
                self.put_object(route, digest, request).await?;
                Ok(StatusCode::CREATED.into_response())
            }
            (&Method::PUT, Some(Address::Document(route, name))) => {
                let writer = self.writer(request.headers()).await?;
                let body = limited(request, route.max_bytes).await?;
                self.put_document(route, name, (&body, writer)).await
            }
            _ => Err(Failure::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "this address can only be read",
            )),
        }
    }

    /// Who is storing a file, once they may.
    async fn writer(&self, headers: &HeaderMap) -> Result<Caller, Failure> {
        if let Some(job) = job(self.state, headers, (&self.claim.files.prefix, self.repo)) {
            let branch = job.ref_name.strip_prefix("refs/heads/");
            if !branch.is_some_and(|branch| self.claim.branches.iter().any(|b| b == branch)) {
                return Err(Failure::new(
                    StatusCode::FORBIDDEN,
                    "builds of this branch may not store files here",
                ));
            }
            return Ok(Caller {
                kind: CallerKind::Agent,
                id: format!("job:{}", job.attempt_id),
                on_behalf_of: None,
                signed_in: None,
            });
        }
        let area = tartan_config::access::extension_area(&self.claim.installation.extension_id);
        let own: Vec<String> = self
            .claim
            .files
            .allow
            .iter()
            .map(|name| format!("{area}.{name}"))
            .collect();
        let allowed: Vec<&str> = PUSH
            .into_iter()
            .chain(own.iter().map(String::as_str))
            .collect();
        crate::git_proxy::git_person(self.state, headers, self.repo, Some(&allowed))
            .await?
            .map(|person| person.caller())
            .ok_or_else(|| {
                Failure::new(
                    StatusCode::UNAUTHORIZED,
                    "sign in with a Tartan access token to store files",
                )
            })
    }

    /// Where the file at `path` is in the store, in one of the installation's folders.
    fn location(&self, folder: &str, path: &str) -> Path {
        let id = &self.claim.installation.installation_id;
        Path::from(format!("files/{id}/{folder}/{path}"))
    }

    async fn read(&self, address: Address<'_>, head: bool) -> Result<Response, Failure> {
        match address {
            Address::Cache(_) => {
                // HTTP cache clients reject cross-origin redirects, including signed links.
                let path = self.location("cache", self.path);
                self.stored(&path, cache::BINARY, (head, false)).await
            }
            Address::Fixed(file) => Ok(text(StatusCode::OK, &file.content_type, file.body.clone())),
            Address::Key => {
                let key = self
                    .signer()?
                    .public_key(self.owner(&self.key_name()))
                    .await?;
                let line = format!("{}:{}\n", key.name, key.key);
                Ok(text(StatusCode::OK, "text/plain; charset=utf-8", line))
            }
            Address::Object(route, _) => {
                let path = self.location("objects", self.path);
                self.stored(&path, &route.content_type, (head, true)).await
            }
            Address::Document(route, _) => {
                let path = self.location("documents", self.path);
                self.stored(&path, &route.content_type, (head, false)).await
            }
        }
    }

    /// Answers with what the store has at `path`, or sends the client where else it may be.
    async fn stored(
        &self,
        path: &Path,
        content_type: &str,
        (head, link): (bool, bool),
    ) -> Result<Response, Failure> {
        let link = link && !head && self.files.links.is_some();
        if head || link {
            let size = match self.files.store.head(path).await {
                Ok(found) => found.size,
                Err(object_store::Error::NotFound { .. }) => return self.elsewhere(),
                Err(error) => return Err(anyhow::Error::from(error).context("find a file").into()),
            };
            if link {
                return redirect(&self.files.link(path).await?);
            }
            let mut response = text(StatusCode::OK, content_type, Body::empty());
            response
                .headers_mut()
                .insert(header::CONTENT_LENGTH, HeaderValue::from(size));
            return Ok(response);
        }
        let found = match self.files.store.get(path).await {
            Ok(found) => found,
            Err(object_store::Error::NotFound { .. }) => return self.elsewhere(),
            Err(error) => return Err(anyhow::Error::from(error).context("read a file").into()),
        };
        let size = found.meta.size;
        let mut response = text(
            StatusCode::OK,
            content_type,
            Body::from_stream(found.into_stream()),
        );
        response
            .headers_mut()
            .insert(header::CONTENT_LENGTH, HeaderValue::from(size));
        Ok(response)
    }

    fn elsewhere(&self) -> Result<Response, Failure> {
        match &self.claim.files.fallback {
            Some(url) => redirect(&format!("{url}/{}", self.path)),
            None => Err(Failure::not_found()),
        }
    }

    async fn put_object(
        &self,
        route: &ObjectRoute,
        digest: [u8; 32],
        request: Request,
    ) -> Result<(), Failure> {
        if length(request.headers()).is_some_and(|length| length > route.max_bytes) {
            return Err(intake::too_large(route.max_bytes));
        }
        let mut id = [0u8; 16];
        getrandom::fill(&mut id).map_err(|error| anyhow::anyhow!("randomness: {error}"))?;
        let target = Target {
            store: &self.files.store,
            route,
            digest,
            upload: self.location("uploads", &hex::encode(id)),
            path: self.location(
                if self.claim.files.cache.is_some() {
                    "cache"
                } else {
                    "objects"
                },
                self.path,
            ),
            facts: self
                .claim
                .files
                .cache
                .is_none()
                .then(|| self.location("facts", self.path)),
        };
        intake::take(&target, request.into_body()).await?;
        Ok(())
    }

    async fn put_document(
        &self,
        route: &DocumentRoute,
        name: &str,
        (body, writer): (&Bytes, Caller),
    ) -> Result<Response, Failure> {
        let invalid = |message: &str| Failure::new(StatusCode::BAD_REQUEST, message);
        let document =
            std::str::from_utf8(body).map_err(|_| invalid("the document is not UTF-8"))?;
        let object = route
            .object_of(document)
            .ok_or_else(|| invalid("the document names no file"))?;
        if !matches!(self.claim.files.find(object), Some(Address::Object(..))) {
            return Err(invalid(
                "the document names a file that can't be stored here",
            ));
        }
        let facts = match self.files.store.get(&self.location("facts", object)).await {
            Ok(found) => {
                let bytes = found.bytes().await.context("read an object's facts")?;
                serde_json::from_slice::<Facts>(&bytes).context("an object's facts")?
            }
            Err(object_store::Error::NotFound { .. }) => {
                return Err(invalid("store the file before the document about it"));
            }
            Err(error) => {
                return Err(anyhow::Error::from(error)
                    .context("an object's facts")
                    .into());
            }
        };
        let args = json!({
            "name": name,
            "document": document,
            "object": {"path": object, "facts": facts},
        });
        let target = (self.repo, &self.claim.installation);
        let reply = crate::extension_routes::call_read_tool(
            self.state,
            target,
            (&route.tool, args),
            writer,
        )
        .await?;
        let checked: Checked = match reply {
            CallReply::Ok(value) => {
                serde_json::from_value(value).context("what the extension's tool answered")?
            }
            CallReply::Failed {
                kind: tartan_forge::CallErrorKind::Invalid,
                message,
                ..
            } => {
                return Err(invalid(&message));
            }
            CallReply::Failed { kind, message, .. } => {
                return Err(
                    anyhow::anyhow!("the extension's tool failed: {kind}: {message}").into(),
                );
            }
        };
        let document = self.signed(checked).await?;
        let stored = self
            .files
            .store
            .put_opts(
                &self.location("documents", self.path),
                PutPayload::from(document),
                PutMode::Create.into(),
            )
            .await;
        match stored {
            Ok(_) => Ok(StatusCode::CREATED.into_response()),
            // The first one stays.
            Err(object_store::Error::AlreadyExists { .. }) => Ok(StatusCode::OK.into_response()),
            Err(error) => Err(anyhow::Error::from(error)
                .context("store a document")
                .into()),
        }
    }

    /// The document to store, with its signature in place.
    async fn signed(&self, checked: Checked) -> Result<String, Failure> {
        let Some(message) = checked.sign else {
            return Ok(checked.document);
        };
        if message.len() > MAX_MESSAGE || checked.document.matches(SIGNATURE).count() != 1 {
            return Err(anyhow::anyhow!("the extension asked for a signature it can't get").into());
        }
        let name = self.key_name();
        let signature = self
            .signer()?
            .sign(self.owner(&name), message.as_bytes())
            .await
            .context("sign a document")?;
        let text = format!("{}:{}", signature.key_name, signature.signature);
        Ok(checked.document.replacen(SIGNATURE, &text, 1))
    }

    fn signer(&self) -> Result<&dyn Signer, Failure> {
        self.files.signer.as_deref().ok_or_else(|| {
            Failure::new(
                StatusCode::NOT_IMPLEMENTED,
                "this forge has no key service to sign with",
            )
        })
    }

    fn owner<'n>(&'n self, name: &'n str) -> KeyOwner<'n> {
        KeyOwner {
            installation_id: &self.claim.installation.installation_id,
            name,
        }
    }

    /// What a new key is called: the forge's host, the repository and a number to count from
    /// when the key is replaced.
    fn key_name(&self) -> String {
        let origin = self.state.access.config.public_url.origin();
        let host = origin.split_once("://").map_or(origin, |(_, host)| host);
        format!("{}/{}-1", host.replace(':', "-"), self.repo.path)
    }
}

/// What an extension's tool answers about a document it accepts.
#[derive(Deserialize)]
struct Checked {
    /// The document to store.
    document: String,
    /// What to sign. The signature, `<key name>:<base64>`, replaces `{signature}` in `document`.
    #[serde(default)]
    sign: Option<String>,
}

fn length(headers: &HeaderMap) -> Option<u64> {
    headers
        .get(header::CONTENT_LENGTH)?
        .to_str()
        .ok()?
        .parse()
        .ok()
}

async fn limited(request: Request, max: usize) -> Result<Bytes, Failure> {
    axum::body::to_bytes(request.into_body(), max)
        .await
        .map_err(|_| intake::too_large(max as u64))
}

/// 307, so that a client keeps its method.
fn redirect(url: &str) -> Result<Response, Failure> {
    let location = HeaderValue::from_str(url).context("a redirect")?;
    let mut response = StatusCode::TEMPORARY_REDIRECT.into_response();
    let headers = response.headers_mut();
    headers.insert(header::LOCATION, location);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

#[cfg(test)]
mod tests {
    use object_store::memory::InMemory;

    use super::*;

    #[tokio::test]
    async fn links_lead_to_the_object_in_the_bucket() {
        let bucket = object_store::aws::AmazonS3Builder::new()
            .with_endpoint("https://bucket.example")
            .with_bucket_name("forge")
            .with_region("auto")
            .with_access_key_id("id")
            .with_secret_access_key("secret")
            .build()
            .expect("a bucket");
        let files =
            ExtensionFiles::new(Arc::new(InMemory::new())).with_links(Arc::new(bucket), "tartan");
        let path = Path::from("files/ins_1/objects/nar/x.nar.zst");
        let link = files.link(&path).await.expect("a link");
        let at = "https://bucket.example/forge/tartan/files/ins_1/objects/nar/x.nar.zst?";
        assert!(link.starts_with(at), "{link}");
        assert!(link.contains("X-Amz-Expires=300") && link.contains("X-Amz-Signature="));
    }
}
