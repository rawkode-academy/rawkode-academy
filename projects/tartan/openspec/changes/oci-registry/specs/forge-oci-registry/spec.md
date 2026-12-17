## ADDED Requirements

### Requirement: Images live under a repository's path
The registry SHALL treat a name whose first element has no dot, and which the deployment does not list as a module, as an image: the shortest prefix of the name that is a repository holds it, and the rest is its sub-name. A name with no such prefix SHALL answer 404 `NAME_UNKNOWN`.

#### Scenario: Sub-image
- **WHEN** a person pushes `acme/api/worker:latest` and `acme/api` is a repository
- **THEN** the repository `acme/api` holds the image, with sub-name `worker`

#### Scenario: Unknown repository
- **WHEN** a client asks for `acme/nope/manifests/v1` and `acme/nope` is not a repository
- **THEN** the registry answers 404

### Requirement: Clients log in with Tartan credentials
`GET /v2/` SHALL answer 401 with `WWW-Authenticate: Basic realm="Tartan"` when no credential is sent, 200 for a valid Tartan access token or CLI session sent as the Basic password or a bearer, and 401 for any other credential. Pushing SHALL need the rights a Git push of the repository needs and pulling the rights a Git fetch needs. A public repository's images SHALL be pullable with no credential; a push with none SHALL answer 401 with the challenge.

#### Scenario: Docker login
- **WHEN** a person runs `docker login` with an access token as the password
- **THEN** `GET /v2/` answers 200

#### Scenario: Anonymous push
- **WHEN** a client starts an upload with no credential
- **THEN** the registry answers 401 with the Basic challenge

#### Scenario: Anonymous pull of a public repository
- **WHEN** a client with no credential pulls a manifest of a public repository's image
- **THEN** the registry serves it

### Requirement: Blob uploads
The registry SHALL accept a blob in one `POST …/blobs/uploads/?digest=` or through a session: `POST` opens it (202 with `Location`), `PATCH` appends a chunk whose `Content-Range` must start at the session's size (else 416), `PUT ?digest=` completes it, `GET` reports its range and `DELETE` cancels it. A blob whose content does not have the given digest SHALL be refused with `DIGEST_INVALID`. A completed blob SHALL be stored by digest and recorded as held by the image. Blobs SHALL be at most 10 GiB.

#### Scenario: Chunked upload
- **WHEN** a client sends a layer in two `PATCH`es and completes it with its digest
- **THEN** the registry answers 201 with the digest, and the image serves the blob

#### Scenario: Wrong digest
- **WHEN** an upload completes with a digest its content does not have
- **THEN** the registry answers 400 and stores nothing

### Requirement: Mounts
`POST …/blobs/uploads/?mount=<digest>&from=<image>` SHALL record the blob as held by the target image and answer 201 when the caller may pull `<image>` and it holds the blob; otherwise it SHALL open an upload session.

#### Scenario: Mount from a sibling image
- **WHEN** a person mounts a layer of `acme/api` into `acme/api/worker`
- **THEN** the registry answers 201 and `acme/api/worker` serves the layer

### Requirement: Manifests and tags
The registry SHALL accept OCI and Docker v2 image manifests and indexes up to 4 MiB by tag or digest. A manifest whose `mediaType` differs from its `Content-Type`, whose media type is not one of those, or whose descriptors lack sha256 digests SHALL be refused with `MANIFEST_INVALID`. A manifest naming a blob (or, for an index, a manifest) the image does not hold SHALL be refused with `MANIFEST_BLOB_UNKNOWN`. Pushing by digest SHALL require the digest to match. A pushed tag SHALL point at the manifest until it is pushed again. Manifests SHALL be served by tag or digest, and `tags/list` SHALL list the image's tags, sorted.

#### Scenario: Missing layer
- **WHEN** a manifest names a layer that was never pushed to the image
- **THEN** the registry answers 400 `MANIFEST_BLOB_UNKNOWN`

#### Scenario: Pull by tag
- **WHEN** a client pulls `acme/api:v1` after it was pushed
- **THEN** the registry serves the pushed bytes with their media type and digest

### Requirement: Registry events
The repository SHALL append `registry.manifest.pushed` when an image first holds a manifest (with `image`, `name`, `digest`, `media_type`, `artifact_type`, `subject`, `size`, `annotations`, `tag` and `pusher`) and `registry.tag.updated` when a tag is created or moved (with `image`, `name`, `tag`, `digest`, `previous` and `pusher`), in the same transaction as the change.

#### Scenario: Same push twice
- **WHEN** the same manifest is pushed under the same tag again
- **THEN** no new event is appended
