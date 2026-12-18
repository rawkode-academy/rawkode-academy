# Tartan MCP with OAuth

> **Deprecated (Node.js adapter):** The `/mcp` Streamable HTTP endpoint is now served natively in
> Rust inside `crates/tartan/src/mcp_server.rs` and `crates/tartan/src/mcp_oauth.rs` with zero
> loopback hops and no Node.js runtime dependency in the container image. This directory is kept
> only as a deprecated historical reference and legacy test harness until all callers migrate.

Connect your MCP client to Tartan once and name the repository in each tool call. This is
Tartan's only MCP server. Sign in to Tartan in
the browser and approve the requested permissions. The workspace's plain `git`
can then clone, fetch and push as the same Tartan account with a short-lived
token the MCP server mints. No personal access token or shared MCP secret is
required. OAuth uses short-lived access tokens internally. Keep them out of
prompts, logs, files, Git URLs and tool results.

## Connect

For the Fly deployment, use `https://code.rawkode.academy/mcp` with Streamable
HTTP and OAuth dynamic client registration. Sign in to Tartan and confirm
the account and permissions. Request `repo:read` for clone and fetch. Add
`repo:write` for push, draft creation and participate or write extension tools. Tartan checks current account rights
on every operation. Each Git token authorizes only the requested repository.

## Tools

| Tool | Scope | What it does |
| --- | --- | --- |
| `get_repository_context` | `repo:read` | HEAD, configuration status and enabled installations |
| `find_projects` | `repo:read` | cuenv projects by name, display name, group or root |
| `get_commit_impact` | `repo:read` | The project roots a commit's changed paths fall under |
| `read_events` | `repo:read` | A resumable page of repository or extension events |
| `list_extension_tools` | `repo:read` | The installed extensions' tools, access levels and input schemas |
| `call_extension_tool` | `repo:read`, `repo:write` for participate and write tools | Calls a listed tool, pinned to its installed package; reads run read-only |
| `get_clone_info` | `repo:read` | The verified clone URL |
| `get_git_credentials` | `repo:read`, `repo:write` to push | A short-lived Git-only token |
| `open_draft_pull_request` | `repo:write` | A same-repository draft after a push |

The repository, project and extension tools call the tree API (`/-/api/tree/<repo>/-/…`) with the
exchanged API token. The gateway admits that token only for repository reads, extension renders and
extension tool calls, with the account's current rights narrowed to the granted scope and never
administration.

## Events

The server advertises the MCP Events extension (`io.modelcontextprotocol/events`) and serves
`events/list` and `events/poll`. `repository.event` takes `{repository}` and carries each event's
type, sequence number and trimmed data. `extension.event` takes `{repository, extension, project?}`
and carries only the type and sequence number, because extension data can be private. A poll with no
cursor starts from now. The opaque cursor wraps the feed's `source` and `after`, so a poll holds no
state in the adapter. When the source changes, the next poll resumes from now with `truncated: true`.
Push (`events/stream`) and webhook delivery are not offered: the adapter answers each request with
JSON and keeps no subscriptions.

## Hosting

The all-in-one image starts the MCP adapter when `TARTAN_MCP_REDIRECT_URI`
is set. `TARTAN_MCP_REDIRECT_URI` takes one or more comma-separated callbacks. The Fly configuration lists the stable callbacks of ChatGPT and Claude (claude.ai and claude.com) for clients
using issuer identification. Tartan advertises RFC 9207 support and returns
`iss` with the authorization response. Registration accepts only the exact
configured redirect and returns the public client ID `tartan-mcp`. The client
uses S256 PKCE and sends the full MCP URL as its resource during authorization
and code exchange. There is no client secret.

For a private installation, set the trusted HTTPS callback once on the
gateway. A local development client can use `http://127.0.0.1:<port>/path`.
Optionally set `TARTAN_MCP_REPO=acme/api` to restrict all grants to one
repository. With neither setting, MCP is disabled.

The gateway forwards `/mcp` to the SDK on loopback port 8787. The container
runs it with a clean environment and connects it back to the gateway on
loopback port 8080. For a standalone gateway, run `npm ci` and `npm start`
in this directory on the same host with Node 24.2+ and
`TARTAN_ORIGIN=https://forge.example.org` set to the public origin without
a trailing slash. Keep sensitive headers, bodies and query strings out of
logs. Rate-limit registration, token minting and exchange at ingress.

## Use from a cloud workspace

Call `get_git_credentials({repository, access})` with `access` of `read` or `push`.
It returns a Git-only token for that one repository, valid for 5 minutes to
read or 2 minutes to push, plus the clone URL. Use it directly:
`git -c http.extraHeader="Authorization: Bearer <token>" clone -- <url>`
and `... push -- <url> HEAD:refs/heads/<branch>`. **The token passes through the
model context**, so it lands in transcripts. Mint a fresh one per operation and
never store or echo it. Each mint is logged with the repository, account and access
level, never the token. Tokens are not single-use because one Git operation
makes several requests. Host branch rules still apply, so force-pushes to
protected refs fail.

## Boundaries and lifetime

The signed-in browser session and current Tartan rights authorize each use.
A single-use code lasts one minute. MCP access lasts up to 30 minutes with
no refresh. The adapter exchanges it for API-only access lasting up to one
minute. `get_git_credentials` exchanges that for Git-only access for at most
five minutes to read or two to push, capped by the parent grant.
Signing out or restarting the gateway invalidates grants. This draft uses
bounded in-memory state on **one gateway process**. Reconnect on expiry.
Existing Tartan authentication for unrelated clients remains unchanged.

## Verify

After `cuenv sync -A` at repository root, run from `projects/tartan` in a
disposable environment with Git HTTP backend, OpenSSL and loopback ports 443 and 8787
available to the test process. The HTTPS fixture uses localhost because
Tartan requires a hostname and the standard HTTPS port.

```sh
npm --prefix mcp ci
npm --prefix mcp test
cargo test --locked -p tartan --features dev-identity --lib
RIVET_ENGINE_BINARY_PATH="$(bash scripts/rivet-engine.sh)" \
  cargo test --locked -p tartan --features dev-identity --test pulls -- --ignored
```

The isolated test uses dev OIDC, synthetic consent requests, Rivet, the real
gateway and repository actor, the MCP SDK and plain `git` over HTTPS with minted tokens.
It substitutes Git HTTP backend and fixture create/resolve endpoints for walgit.

**Hosted acceptance is still required.** In a permitted sandbox with real
walgit, verify callback registration, browser consent, discovery, job network
access, concurrent Git and MCP operation, push permissions, draft readback,
denials, redacted logs and logout. A plugin alone does not provide a shell,
authenticate Git or add Tartan to the GitHub picker.
