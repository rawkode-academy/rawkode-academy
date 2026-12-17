# Tasks

## 1. Repository actor

- [x] 1.1 Add `oci_blobs`, `oci_manifests` and `oci_tags` to the repository actor, with `recordOciBlob`, `ociBlob`, `resolveOciManifest`, `listOciTags` and `putOciManifest`
- [x] 1.2 Append `registry.manifest.pushed` and `registry.tag.updated` in the same transaction, only for new manifests and moved tags

## 2. Gateway

- [x] 2.1 Route `/v2/` names to modules (first element has a dot, or listed) or images; module writes stay 405
- [x] 2.2 Share Git's credential check (`tartan_person`) and answer `GET /v2/` with a Basic challenge without a credential
- [x] 2.3 Blob uploads: monolithic `POST ?digest=`, sessions with `PATCH` (Content-Range checked) and `PUT ?digest=`, `GET` status, `DELETE`; buffer up to 8 MiB, else multipart under `registry/uploads/`; unit tests
- [x] 2.4 Cross-image mounts when the caller may pull the source and it holds the blob; else open a session
- [x] 2.5 Manifest `PUT` by tag or digest (4 MiB limit, media type checks, referenced content must be held); `GET`/`HEAD` by tag or digest; tag lists

## 3. Tests and docs

- [x] 3.1 Integration test on the real Rivet engine: login, uploads, manifests, anonymous pulls, mounts, module names read only, events (`tests/oci_registry.rs`)
- [x] 3.2 Update `access.rs` and `extensions.rs` for the 401 on `/v2/`
- [x] 3.3 Docs: new Images page, registry section in Deploying, event types in Events
- [x] 3.4 Push a real image with `docker` against a local forge (`TARTAN_DOCKER_E2E=1` adds docker login, push and pull to the integration test)
- [x] 3.5 CI's tartan-container workflow pushes the Tartan image it builds to a forge and pulls it back (`TARTAN_E2E_IMAGE`, job registry-e2e); publishing waits for it
- [ ] 3.6 Run scripts/e2e.sh
