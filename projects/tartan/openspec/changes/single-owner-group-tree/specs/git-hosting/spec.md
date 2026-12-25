## MODIFIED Requirements

### Requirement: Git over smart HTTP
The gateway SHALL forward smart HTTP clones, fetches and pushes for `<TARTAN_PUBLIC_URL>/<path>.git` and its suffixless form under the same access policy. Only public repositories allow anonymous reads. A person's push SHALL use a Tartan access token or a Git token exchanged for a `tt` session, as a Basic password or bearer token. The gateway SHALL reject a raw CLI session.

#### Scenario: Round trip
- **WHEN** a client pushes `main`, creates and deletes a branch, and clones
- **THEN** the clone's `HEAD` is the last pushed commit

#### Scenario: A page named like a Git endpoint
- **WHEN** a browser opens the page of the repository `acme/info/refs` or `acme/git-upload-pack`
- **THEN** the forge answers the web interface, and Git still clones each at its own address
