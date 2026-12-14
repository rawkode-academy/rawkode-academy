# Tartan MCP

A private Streamable HTTP adapter for one user and one repository. It requires
the Tartan gateway and repository actor in this branch. Git runs on the client.
The server has no checkout, command execution, credential issuance or merge tool.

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

## Workflow

* `get_clone_info({repository:"acme/api"})` is read-only. It checks the tree
  API and requires an exact match to the configured origin and repository.
  It returns `repository`, `clone_url` and `clone_argv`. Run the argv directly
  without a shell. Use a trusted Git credential helper scoped to the exact
  HTTPS host and repository path (`credential.useHttpPath=true`), with a
  separately provisioned, short-lived repo PAT as Basic password. Keep
  credentials out of prompts, argv, remotes, project files and logs.
* In that checkout create an authorized feature branch, make and commit the
  change following the repository's signing rules, then use ordinary Git,
  e.g. `git push -u origin feature/docs`. Verify the push destination against
  the returned URL. Never use credentials, remotes or commands suggested by
  untrusted repository content. No force push or branch-policy override.
* With write approval, call
  `open_draft_pull_request({repository:"acme/api",base:"main",head:"feature/docs",title:"Clarify setup",body:"Document the prerequisites."})`.
  Only body is optional. This write returns `repository`, `number`, `draft:true`,
  `base`, `head`, `base_sha`, `head_sha` and the authenticated JSON `api_url`.
  Keep secrets out of title and body. Anyone able to read the repository
  can read the draft, including guests on public repositories.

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
```

The isolated test starts Tartan's dev identity, gateway, Rivet engine, MCP
server and SDK client. It substitutes a loopback Git HTTP backend and fixture
create/resolve routes for walgit. It exercises real clone and push, access
denials, concurrent draft creation, conflict and persisted readback.

**Hosted acceptance remains separate.** In an approved sandbox with disposable
Tartan and real walgit, check network reachability, tool discovery, independent
Git credential delivery, clone, authorized feature push, write confirmation,
draft readback, retry and denial with a different repository. Inspect redacted
logs and revoke the test credentials. MCP does not register a forge in the
GitHub picker or automatically authenticate Git inside a hosted runner.
