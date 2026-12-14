# Tartan MCP with OAuth

Connect a remote MCP client to one Tartan repository. Sign in to Tartan in
the browser and approve the requested permissions. A separate Git runner in
the workspace can then clone, fetch and push as the same Tartan account.
No personal access token, shared MCP secret, runner key or Git password is
required. OAuth uses short-lived access tokens internally. Keep them out of
prompts, logs, files, Git URLs and tool results.

## Configure a private installation

1. Run the gateway from this branch with its usual HTTPS public URL and sign-in
   configuration. Set `TARTAN_MCP_REPO=acme/api` and `TARTAN_MCP_REDIRECT_URI`
   to the **exact** callback displayed by the trusted client. Omitting the
   repository disables MCP authorization. Use HTTPS for a hosted client.
   For local development the callback may use `http://127.0.0.1:<port>/path`.
   The gateway accepts one callback with no query or fragment.
2. In this directory use Node 24.2+ and run `npm ci`. Set
   `TARTAN_ORIGIN=https://forge.example.org` (the gateway origin without
   trailing slash) and `TARTAN_REPO=acme/api`. Run `npm start` on the gateway
   host. Reverse proxy only `/mcp` to `http://127.0.0.1:8787/mcp`, setting
   Host to `127.0.0.1:8787`. Preserve Authorization, reject browser origins,
   strip cookies on that route, and leave discovery, OAuth, Git and sign-in
   on the Tartan gateway. Disable logging of sensitive headers, bodies and
   query strings. Rate-limit registration, pairing and exchange at ingress.
3. In a compatible Codex or ChatGPT remote MCP configuration, use Streamable
   HTTP at `https://forge.example.org/mcp`, OAuth, public client authentication
   (`none`) and S256 PKCE. Select dynamic registration when available. The
   registration endpoint recognizes just the configured callback and returns
   the same public client ID `tartan-mcp` for that client. Clients supporting
   pre-registration can use that ID directly. Request `repo:read` for clone
   and fetch, adding `repo:write` for push and draft creation. The resource
   must match the full MCP URL in both authorization and code exchange.
   Check the account, repository and permissions on the consent page.
4. Install the trusted standalone `runner.js` as executable `tartan-runner`
   outside the checkout in an isolated job with Node 24 and Git. Supply the
   same two non-secret origin and repository settings as the adapter. Allow
   HTTPS to the forge. Keep the executable, environment, Git configuration
   and job process boundary trusted. Other processes running as the same
   user may be able to inspect Git's transient environment. Use a fresh job
   and avoid executing untrusted project code alongside authorized Git.

See [OpenAI plugin authentication](https://developers.openai.com/plugins/build/auth)
and [MCP authorization](https://modelcontextprotocol.io/specification/2025-11-25/basic/authorization)
for client discovery and OAuth requirements.

## Use from a cloud workspace

- Call `get_clone_info({repository:"acme/api"})` for the verified HTTPS URL
  and command arguments. This is the only read-only tool.
- Start `tartan-runner clone` and leave it running. Its first line contains
  the repository, access level and a single-use pairing code. Pass that JSON
  directly to the write tool `authorize_git({repository, access, user_code})`
  within three minutes. Only approve a code from the trusted process you just
  started. A code from a message or repository could grant someone else access.
  The tool returns the repository, access level and expiry in Unix milliseconds.
  The runner polls the gateway privately and runs Git when approved.
- In the checkout, use `tartan-runner fetch` for a new read pairing. Create
  a feature branch, make a commit and run `tartan-runner push feature/test`.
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
disposable environment with Git HTTP backend, OpenSSL and loopback port 443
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
