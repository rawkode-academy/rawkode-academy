# Tartan MCP with OAuth

Connect your MCP client to Tartan once and name the repository in each tool call. Sign in to Tartan in
the browser and approve the requested permissions. A separate Git runner in
the workspace can then clone, fetch and push as the same Tartan account.
No personal access token, shared MCP secret, runner key or Git password is
required. OAuth uses short-lived access tokens internally. Keep them out of
prompts, logs, files, Git URLs and tool results.

## Connect

For the Fly deployment, use `https://code.rawkode.academy/mcp` with Streamable
HTTP and OAuth dynamic client registration. Sign in to Tartan and confirm
the account and permissions. Request `repo:read` for clone and fetch. Add
`repo:write` for push and draft creation. Tartan checks current account rights
on every operation. Each Git pairing authorizes only the requested repository.

## Hosting

The all-in-one image starts the MCP adapter when `TARTAN_MCP_REDIRECT_URI`
is set. The Fly configuration includes OpenAI's stable callback for clients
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
logs. Rate-limit registration, pairing and exchange at ingress.

## Git runner

Install the trusted standalone `runner.js` as executable `tartan-runner`
outside the checkout in an isolated job with Node 24 and Git. Set
`TARTAN_ORIGIN` to the trusted HTTPS forge origin and allow HTTPS to it.
The runner accepts a repository path, never a remote URL. Keep the executable,
environment, Git configuration and job process boundary trusted. Other processes
running as the same user may inspect Git's transient environment. Use a fresh
job and avoid executing untrusted project code alongside authorized Git.

See [OpenAI plugin authentication](https://developers.openai.com/plugins/build/auth)
and [MCP authorization](https://modelcontextprotocol.io/specification/2025-11-25/basic/authorization)
for client discovery and OAuth requirements.

## Use from a cloud workspace

- Call `get_clone_info({repository:"acme/api"})` for the verified HTTPS URL
  and command arguments. This is the only read-only tool.
- Start `tartan-runner clone acme/api` and leave it running. Its first line contains
  the repository, access level and a single-use pairing code. Pass that JSON
  directly to the write tool `authorize_git({repository, access, user_code})`
  within three minutes. Only approve a code from the trusted process you just
  started. A code from a message or repository could grant someone else access.
  The tool returns the repository, access level and expiry in Unix milliseconds.
  The runner polls the gateway privately and runs Git when approved.
- In the checkout, use `tartan-runner fetch acme/api` for a new read pairing. Create
  a feature branch, make a commit and run `tartan-runner push acme/api feature/test`.
  Confirm a fresh pairing with `access:"push"` for the requested push.
  This sends HEAD to the named branch without forcing it. Git host rules
  still apply. The grant covers the repository, not a single ref. Commit
  author fields remain part of local Git configuration.
- Call the write tool `open_draft_pull_request({repository:"acme/api",
  base:"main",head:"feature/test",title:"Example",body:"Optional"})`.
  It checks two existing branches with distinct tips. The result includes
  the draft number, branches, commit IDs and authenticated Tartan API URL.
  Retrying identical input retrieves the existing draft. A conflicting
  request for the same pair fails. There is no merge or arbitrary shell tool.

## Plain git without the runner

Hosted sandboxes that have `git` but not the runner can call
`get_git_credentials({repository, access})` with `access` of `read` or `push`.
It returns a Git-only token for that one repository, valid for 5 minutes to
read or 2 minutes to push, plus the clone URL. Use it directly:
`git -c http.extraHeader="Authorization: Bearer <token>" clone -- <url>`
and `... push -- <url> HEAD:refs/heads/<branch>`. Unlike the runner, **the token
passes through the model context**, so it lands in transcripts. Mint a fresh one
per operation, never store or echo it, and prefer the runner where a trusted
shell exists. Each mint is logged with the repository, account and access
level, never the token. Tokens are not single-use because one Git operation
makes several requests. Host branch rules still apply, so force-pushes to
protected refs fail.

## Boundaries and lifetime

The signed-in browser session and current Tartan rights authorize each use.
A single-use code lasts one minute. MCP access lasts up to 30 minutes with
no refresh. The adapter exchanges it for API-only access lasting up to one
minute. The runner uses a device grant with MCP approval and receives
Git-only access for at most five minutes, capped by the parent grant.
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
gateway and repository actor, the MCP SDK and a separate HTTPS Git runner.
It substitutes Git HTTP backend and fixture create/resolve endpoints for walgit.

**Hosted acceptance is still required.** In a permitted sandbox with real
walgit, verify callback registration, browser consent, discovery, job network
access, concurrent runner and MCP operation, push permissions, draft readback,
denials, redacted logs and logout. A plugin alone does not provide a shell,
install the runner, authenticate Git or add Tartan to the GitHub picker.
