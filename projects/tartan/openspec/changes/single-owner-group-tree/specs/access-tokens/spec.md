## ADDED Requirements

### Requirement: Tokens have scopes, an optional list of repositories and an expiry
Scopes SHALL be any of `read`, `write` and `admin`. `repos`, when given, SHALL list repository paths (`acme/platform/api`) or group prefixes (`acme/platform/*`, matching every repository at any depth below that group). The expiry SHALL be 1 to 365 days. Unknown scopes or malformed entries SHALL be refused with 400.

#### Scenario: Too long
- **WHEN** a token is requested with `expires_in_days: 400`
- **THEN** it is refused with 400

#### Scenario: Malformed repository entry
- **WHEN** a token is requested with `repos: ["acme//api"]`
- **THEN** it is refused with 400

### Requirement: A repository-limited token reaches only its repositories
A token with `repos` SHALL be refused with 403 on every route not addressed to a listed repository or, for reads, a group above one, including `POST /tree`, `PUT /placements` and `/subscribers/**`. `GET /-/api/me` and `GET /-/api/people` SHALL answer it as any token.

#### Scenario: Repository-limited token
- **WHEN** a token limited to `acme/web` reads `acme/api`'s extensions
- **THEN** it is refused with 403

#### Scenario: Group-limited token
- **WHEN** a token limited to `acme/platform/*` reads the extensions of `acme/platform/tools/lint`
- **THEN** the answer is returned, and the same token reading `acme/web`'s extensions is refused with 403

#### Scenario: Repo-limited admin token creates a group
- **WHEN** an owner's `admin` token limited to `acme/web` calls `POST /tree`, `PUT /placements` or reads a subscriber's event stream
- **THEN** each is refused with 403

#### Scenario: Repo-limited token asks who it is
- **WHEN** a token limited to `acme/web` calls `GET /-/api/me`
- **THEN** it answers the token's principal

## MODIFIED Requirements

### Requirement: A token acts as an agent on behalf of its DID
A request with `Authorization: Bearer tartan_pat_…` SHALL act as the principal `{kind: agent, id: "token:<id>", on_behalf_of: <DID>}`, with the rights of its scopes intersected with the rights its DID has at the time of the request.

#### Scenario: Owner removed
- **WHEN** a DID with an `admin` token is removed from `owners` and the forge restarts
- **THEN** the token can no longer create groups or repositories

## REMOVED Requirements

### Requirement: Tokens have scopes, an optional repository list and an expiry
**Reason**: Orgs are removed, so the requirement is restated for the tree.
**Migration**: See "Tokens have scopes, an optional list of repositories and an expiry".
