# Proposal

## Why

Repositories build container images, Helm charts and other OCI artifacts, and today those have to go to another registry (ghcr for Tartan itself). The forge already serves the read half of the OCI Distribution API at `/v2/` for the CUE modules its deployment lists, and already stores content by digest in the object store. Letting people push images under a repository's path, with the same tokens and rights as Git, keeps code and what is built from it in one place, and gives extensions events to act on.

## What Changes

- **Push and pull of images** under a repository's path (`<forge>/acme/api`, `<forge>/acme/api/worker`): blob uploads in one request or in chunks, cross-image mounts, manifest and index pushes by tag or digest, tag lists. Names whose first element has a dot stay CUE modules and stay read only.
- **Authentication**: `GET /v2/` answers 401 with a Basic challenge when no credential is sent, so clients log in, and 200 for a valid Tartan credential. Pushing needs the rights a Git push needs and pulling the rights a Git fetch needs, checked with the same credentials. A public repository's images can be pulled anonymously.
- **Index in the repository actor**: which blobs, manifests and tags each image holds, so an image serves only its own content while the bytes are stored once.
- **Events**: `registry.manifest.pushed` and `registry.tag.updated` in the repository's log, in the same transaction as the index change.
- **Not in this change**: deleting tags and manifests, the referrers API, retention from `tartan.cue`, garbage collection, the OCI conformance suite, and the OCI extension's UI. They follow in later changes.

## Capabilities

### New Capabilities
- `forge-oci-registry`: images under a repository's path: names, access, uploads, manifests, tags and events.

### Modified Capabilities
- `forge-cue-registry`: `/v2/` now asks for a credential when none is sent; writes stay refused for module names only.

## Impact

- Code: `crates/tartan/src/registry.rs` (routing by name kind, `/v2/` login check, shared responses), new `crates/tartan/src/registry_images.rs` (access, uploads, manifests), `crates/tartan/src/git_proxy.rs` (credential check shared with the registry), new `crates/tartan-forge/src/actors/oci.rs` (the repository actor's tables, actions and events).
- APIs: the OCI Distribution push endpoints under `/v2/<repository path>[/<sub-name>]/`.
- Clients: anonymous `GET /v2/` changes from 200 to 401. `cue` and Tartan's own evaluator never request it, and container clients expect it.
- Storage: blobs larger than 8 MiB stream to the object store as multipart uploads under `registry/uploads/` and are copied to `registry/blobs/sha256/<hex>` when complete.
