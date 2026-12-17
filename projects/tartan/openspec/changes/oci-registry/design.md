# Design

## Context

- `crates/tartan/src/registry.rs` serves `GET`/`HEAD` for manifests, blobs and tag lists of the CUE modules the deployment lists. Blobs and manifests live in the object store under `registry/blobs/sha256/<hex>`, module tags under `registry/manifests/<name>/<tag>`. Blob reads already stream from the object store.
- Git's smart HTTP proxy (`git_proxy.rs`) checks a Tartan access token, CLI session or MCP Git token, as a Basic password or a bearer, against the forge-wide rights and a token's repository limits.
- Tree slugs are lowercase letters, digits and `-`. A CUE module path's first element always has a dot.
- The forge runs as one gateway process (Fly, one machine).

## Goals / Non-Goals

**Goals:** a registry Docker, Podman, ORAS, Helm and Flux can push to and pull from with a Tartan token; content scoped per repository; events for extensions.

**Non-Goals (later changes):** deletes, referrers, retention, garbage collection, conformance suite, the OCI extension, presigned redirects for blob reads.

## Decisions

### One `/v2/` for modules and images, told apart by the first element
A name whose first element contains a dot is a module; anything else is an image under the tree. Existing `CUE_REGISTRY` settings keep working, and no prefix is needed in image names. A name the deployment lists as a module is always a module.

### An image belongs to the shortest prefix of its name that is a repository
`acme/api/worker` walks `acme` (group), `acme/api` (repository), and stops: the image is the repository's, with sub-name `worker`. Repositories cannot hold children, so the walk is unambiguous.

### Basic challenge, not a token service
`GET /v2/` answers 401 `Basic realm="Tartan"` without a credential, since Docker only sends credentials to a registry whose ping asked for them. Every client sends the login credential as Basic on each request, which the gateway checks exactly as it checks Git's. A bearer token service (`realm=…/token`) can be added later if a client needs it.

*Alternative:* keep `/v2/` at 200 for anonymous callers. Docker would then never send credentials and pushes would fail.

### Bytes in the object store, membership in the repository actor
Blobs and manifests stay in the shared CAS, so identical layers are stored once. The repository actor's `oci_blobs`, `oci_manifests` and `oci_tags` tables say what each image holds, and the gateway serves a digest under an image only when the actor says the image holds it. A manifest is recorded only when the image holds everything it names. Events are appended in the same transaction.

### Upload sessions in gateway memory
A session holds a SHA-256 hasher and either a buffer (up to 8 MiB) or an object-store multipart upload to `registry/uploads/<id>`, which is copied to the digest's path on completion. Sessions are kept in memory with a one hour limit; a restart forgets them and clients restart the upload. This fits the single gateway the forge runs as. Several gateways would need sessions keyed to one of them or stored in an actor.

## Risks / Trade-offs

- Anonymous `/v2/` is now 401. `cue` and rscue resolve resources directly and never ping, so CUE resolution is unaffected; tests that asserted 200 are updated.
- Rights are forge-wide (`write` means push to any repository), as for Git. Per-repository membership will narrow both at once.
- Unreferenced blobs and abandoned multipart objects stay in the store until garbage collection exists.
