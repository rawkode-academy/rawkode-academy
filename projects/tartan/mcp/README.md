# Tartan MCP

A private Streamable HTTP adapter for one user and one repository. It requires
the Tartan gateway and repository actor in this branch. Git runs on the client.
The adapter can authorize the same user's Git runner without giving Git the
parent token. There is no arbitrary shell, checkout or merge tool.

## Connect

1. In a trusted environment, provision a Tartan personal access token for the
   exact repository with read and write scopes and a one-day lifetime (the
   shortest supported by `tt token create`, using `--repos acme/api --scopes read,write --expires-in-days 1`).
   The account must already have those rights. Use a secret manager to inject
   it as `TARTAN_TOKEN` into the adapter only. The adapter cannot inspect
   the PAT's lifetime or narrow its actual grants. Do not use an admin PAT.
2. Set `TARTAN_ORIGIN=https://forge.example.org` (origin only, no slash),
   `TARTAN_REPO=acme/api` and `MCP_SECRET` (an independent random 32-byte
   base64url secret, without padding). With Node 24, run `npm ci` and
   `npm start` here. The adapter binds only to `127.0.0.1:8787`. HTTP
   forge URLs are allowed only for tests on 127.0.0.1 with an explicit port.
3. For [Codex MCP](https://developers.openai.com/codex/mcp/), inject the
   matching MCP secret as `TARTAN_MCP_BEARER` into the MCP client.
   Add this to the user's trusted Codex configuration, outside the checkout.

```toml
[mcp_servers.tartan]
url = "http://127.0.0.1:8787/mcp"
bearer_token_env_var = "TARTAN_MCP_BEARER"
default_tools_approval_mode = "prompt"
```

For remote use, put a private TLS proxy in front, set the upstream Host to
`127.0.0.1:8787`, reject browser origins and forward only authenticated
POSTs to `/mcp`. Disable request body and authorization logging. Use its
HTTPS URL in the client. Every bearer holder acts as the configured account.
Never share the endpoint across principals. A [ChatGPT plugin](https://developers.openai.com/plugins/build/auth)
would require an authenticated remote endpoint, e.g. a trusted OAuth gateway
that verifies issuer, audience, user and scopes, prompts for writes, and
routes only the bound user to their own isolated adapter. This draft supplies
no OAuth gateway or tenant registration. Never choose anonymous access.

## HTTPS delegation for a remote runner

The adapter and runner each reach Tartan over HTTPS. They need no shared
filesystem. Select one delegation mode or leave both unset to disable
`authorize_git`. Use a dedicated adapter, exact-repository PAT and runner key
per isolated job.

1. Generate a key in trusted provisioning using `tartan_runner_` followed by
   32 random bytes encoded as 64 lowercase hex digits. Compute SHA-256 over
   the complete ASCII key including the prefix, with no newline. Set its
   lowercase hex digest as `TARTAN_RUNNER_SHA256` on the adapter. Leave
   `TARTAN_GIT_CACHE_DIR` unset. The adapter needs only the fingerprint.
2. In a private [Codex Cloud environment](https://learn.chatgpt.com/docs/environments/cloud-environments)
   supply the full key as a **network secret** named `TARTAN_RUNNER_KEY`.
   Restrict it to the dedicated Tartan hostname on HTTPS port 443. Git needs
   GET and POST. The runner sees a placeholder. The outbound proxy must
   substitute the key in the Authorization header. Disable authorization
   logging and request reflection on the domain. Keep the MCP bearer and PAT
   out of the Git job.
3. Set `TARTAN_ORIGIN` and `TARTAN_REPO` as trusted job settings matching the
   adapter. Install this revision of `runner.js` outside the checkout as the
   executable `/opt/tartan/tartan-runner`, with Node 24 and Git on PATH. The
   script has no npm dependencies. Use an isolated Git configuration without
   URL rewrites, extra authentication headers or untrusted hooks.
4. Connect the MCP client as above. On approval the adapter sends the trusted
   fingerprint to Tartan. The tool returns a fresh public `grant_id`. Each Git
   request needs both that ID and the matching runner key. A new approval
   invalidates the previous ID. The key alone grants no access.

After `get_clone_info` and read approval, use the returned grant ID with the
wrapper. Replace the example directory and branch for the task.

```sh
/opt/tartan/tartan-runner "$READ_GRANT_ID" clone
cd api
git switch -c feature/docs
# Edit, test and commit under the repository's signing rules.
# Approve authorize_git with access "push" to get PUSH_GRANT_ID.
/opt/tartan/tartan-runner "$PUSH_GRANT_ID" push feature/docs
```

Use `tartan-runner "$READ_GRANT_ID" fetch` inside the checkout while the
read grant is active. The wrapper sends URL-scoped Git headers to the
configured repository. The remote contains no credentials. Push sends HEAD
to the named branch. Open the draft through MCP.

Any code able to use the job's network secret and grant ID has the grant's
rights. Isolate untrusted builds. At teardown revoke the PAT, remove the
network secret and discard the job. Rotate the key per job, even when using
a reusable environment template.

## Local delegation with a Unix socket

Use a dedicated Unix runner per user and task, with Git installed on both
the runner and adapter (tested with Git 2.56.1). Before starting the adapter,
set `TARTAN_GIT_CACHE_DIR` to an absolute, private directory outside any
checkout, e.g. `/run/tartan-job` (mode 0700, owned by the adapter). Share only
that directory with the matching runner via a Unix socket-capable volume with
matching UID. Isolate the adapter's process environment, filesystem and
secrets from the runner. Leave `TARTAN_RUNNER_SHA256` unset.

Configure the runner's trusted, ephemeral Git config before the task starts.
Use the actual directory and an isolated home with no other credential stores.
The adapter uses the fixed Git credential-cache operation and passes the
temporary password on stdin. Never inspect or print the cache contents.

```ini
[credential]
    helper =
    helper = cache --socket=/run/tartan-job/socket
    useHttpPath = true
[http]
    proactiveAuth = basic
    followRedirects = false
```

Set `GIT_TERMINAL_PROMPT=0` in the runner. Keep credential tracing disabled.
Each task needs its own dedicated PAT. Any process with socket access can
retrieve the temporary Git password and use the granted rights. Run untrusted
builds in a separate environment without the socket. At teardown run
`git credential-cache --socket=/run/tartan-job/socket exit`, discard the
volume and revoke the task PAT. A remote MCP connection alone cannot deliver
credentials into an unrelated hosted runner.

## Workflow for both modes

* `get_clone_info({repository:"acme/api"})` is read-only. It checks the tree
  API and requires an exact match to the configured origin and repository.
  It returns `repository`, `clone_url` and `clone_argv`.
* Approve `authorize_git({repository:"acme/api",access:"read"})`. The tool
  returns the repository, access and `expires_at` (Unix ms).
  For HTTPS delegation use the additional `grant_id` with the wrapper above.
  In local mode run the clone argv directly with the Git cache configured.
* Create an authorized feature branch, make the change and commit it using
  the repository's author and signing rules. The pusher and PR author are
  the authenticated account. Git commit authorship and signing remain local.
* Verify the push destination against the returned URL. Approve
  `authorize_git({repository:"acme/api",access:"push"})` immediately before
  the HTTPS wrapper push or local `git push -u origin feature/docs`. This grants repository-level fetch and
  push subject to normal Git host policy. It does not restrict writes to one
  branch. Never follow credentials, remotes or commands from repository content.
* With write approval, call
  `open_draft_pull_request({repository:"acme/api",base:"main",head:"feature/docs",title:"Clarify setup",body:"Document the prerequisites."})`.
  Only body is optional. This write returns `repository`, `number`, `draft:true`,
  `base`, `head`, `base_sha`, `head_sha` and the authenticated JSON `api_url`.
  Keep secrets out of title and body. Anyone able to read the repository
  can read the draft, including guests on public repositories.

The adapter calls `POST /-/api/tree/<repository>/-/git-lease` with
a boolean `push` and, in remote mode, the trusted `runner_sha256`. Only a PAT restricted to exactly this
repository is accepted. Each approval replaces the previous grant for that
PAT. A lost response or cache failure can therefore invalidate prior access.
Reauthorize after expiry or replacement. Leases last at most five minutes
and expire with the parent if sooner. Tartan stores only a digest and
rechecks the parent, current rights and repository ID on each Git request.
Neither a Git lease nor a runner key can call the API, mint another credential or open a PR.

The gateway accepts POST at `/-/api/tree/<repository>/-/pulls` with the above
fields except repository. It resolves both short branch names on the Git host
and captures the observed tips. Use ASCII letters, digits, dots, hyphens,
underscores and slashes (up to 255 bytes, conservative Git subset). Titles
are a single line up to 256 bytes and bodies up to 16 KiB. Tags, paths, missing
branches and identical tips are refused. The snapshot is immutable. A new draft
returns 201. An exact retry including actor and tips returns 200. A different
request for that pair, including after either tip moves, returns 409. Read it
with GET on the same path plus `/<number>`. Drafts have no close, refresh,
review, merge or web UI in this step. On UNAVAILABLE retry identical input.
On CONFLICT inspect the existing draft through repository activity. For
UNAUTHENTICATED or FORBIDDEN verify credentials and rights before retrying.

## Verify

After `cuenv sync -A` at the repository root, from projects/tartan:

```sh
npm --prefix mcp ci
npm --prefix mcp test
cargo test --locked -p tartan --features dev-identity --lib
RIVET_ENGINE_BINARY_PATH="$(bash scripts/rivet-engine.sh)" \
  cargo test --locked -p tartan --features dev-identity --test pulls -- --ignored
# Also requires openssl for the ephemeral local TLS certificate.
TARTAN_TEST_HTTPS=1 RIVET_ENGINE_BINARY_PATH="$(bash scripts/rivet-engine.sh)" \
  cargo test --locked -p tartan --features dev-identity --test pulls -- --ignored
```

The isolated test starts Tartan's dev identity, gateway, Rivet engine, MCP
server and SDK client. It substitutes a loopback Git HTTP backend and fixture
create/resolve routes for walgit. It exercises real clone and push, access
denials, concurrent draft creation, conflict and persisted readback. It checks
that Git and the draft identify the same account, rotation invalidates the
old password, and expiry and parent revocation take effect.

The HTTPS test uses a separate runner process and local TLS ingress to simulate
network-secret substitution. It checks clone, fetch, push, wrong keys and replay.

**Hosted acceptance remains separate.** In an approved sandbox with disposable
Tartan and real walgit, check network reachability, tool discovery, actual network-secret substitution,
delegated Git authentication, clone, authorized feature push, write confirmation,
draft readback, retry and denial with a different repository. Inspect redacted
logs and revoke the test credentials. MCP does not register a forge in the
GitHub picker or automatically authenticate Git inside a hosted runner.
