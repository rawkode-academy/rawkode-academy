# Design

## Context

- Core push mirrors (rawkode-academy#2078): `tartan.cue` `mirrors: <name>: {url, force, prune}`; the repository actor stores them in `repo_mirrors`; the gateway worker (`crates/tartan/src/mirror.rs`) keeps a bare copy per repository, fetches from walgit, pushes over SSH with `--force-with-lease` per ref, and sweeps every 600 s. Keys are Ed25519, made by the forge, kept in the `SecretStore` (`crates/tartan/src/secrets.rs`) as `mirrors/<repo id>/<mirror>`. GitHub's host keys are built in; `forge.cue` adds others under `mirrors: known_hosts`.
- The `tartan:ext` world (`wit/tartan.wit`) gives components `sql`, `kv`, `host` (config, time, random), buffered `effects` (emit, notify, timers) and `calls`. Exports include `on-event`, `on-timer`, `render`, `call-tool`. Each call has 10 s wall-clock and 128 MiB. Components have no network and no Git.
- `ref.updated` events carry the ref, old and new sha.
- KMS backends for the `SecretStore` (AWS, GCP, Infisical) land separately (rawkode-academy#2083).

## Goals / Non-Goals

**Goals:**
- Mirrors as an installable extension with the behaviour of core mirrors: same safety model, same status states, same keys.
- Secrets and outbound Git that any extension can request, with private keys never in WebAssembly and egress only to allowed hosts.
- One place to audit egress: the deployment's `forge.cue`.

**Non-Goals:**
- HTTPS pushes with tokens. Access is SSH deploy keys only.
- General network access (HTTP, raw sockets) for components. The allow list is built so later effects can share it.
- Pull mirrors (GitHub → Tartan). "Refresh main" stays the way to import GitHub's main.

## Decisions

### The host does the I/O; the extension holds the policy
The component decides what to push (which refs, which leases, force, prune) and records results. The host does key handling, SSH, Git and network. Rationale: keys stay out of WebAssembly, pushes outlive the 10 s call limit, and the push engine stays one tested implementation. Alternative considered: WASI sockets plus a Git library in the component; rejected because the key would sit in component memory and every extension would ship its own Git.

### `git-push` is an effect with an asynchronous result
`effects.git-push(job, url, updates, key)` is buffered like other effects and applied only if the call succeeds. The host queues the job (at most 2 concurrent per forge, one per installation and URL at a time), runs it, and delivers `git.pushed {job, url, updated, rejected: [{ref, reason}], error}` to the same installation through normal event delivery. Rationale: a monorepo push takes minutes; at-least-once delivery means the extension must treat `git.pushed` as idempotent by `job`.

### Egress is the intersection of manifest and deployment grant
The manifest declares `permissions: egress: ["github.com:22", ...]` (host or `*.`-suffix wildcard, explicit port). `forge.cue` grants `extensions: "<id>": egress: [...]`. The host allows a destination only if it matches both. Before each push the host parses the URL (the same SSH URL rules as core mirrors), matches host and port, and refuses with `egress_denied`. Rationale: the publisher states the most the extension can reach; the operator decides what it may reach here; a repository's `tartan.cue` cannot widen either. No DNS-based checks: SSH host key checking (`StrictHostKeyChecking=yes`, built-in GitHub keys plus `mirrors: known_hosts`, renamed to `known_hosts` at the top of `forge.cue`) binds the name to the server.

### Secrets are named per installation
`secrets.ssh-key(name)` stores under `ext/<installation id>/<name>`; names follow `SecretStore::valid_name`. Only the installation that made a key can get its public half or forget it. Uninstalling the extension deletes the installation's secrets. Rationale: installations are already the unit of isolation for SQL and kv.

### Key continuity on migration
When the Mirrors extension calls `ssh-key("github")` for a repository whose core key `mirrors/<repo id>/github` exists and no `ext/...` key does, the host moves the core key to the installation's name. This one-time adoption is removed after the core mirror code is gone and every deployment has run it. Rationale: the deploy key already added on GitHub keeps working.

### Refs come from the applied commit's repository state
`git.refs()` returns `{name, sha}` for `refs/heads/*` and `refs/tags/*` from the Git host at call time, limited to 10 000 refs. Allowed in `on-event`, `on-timer` and `init`; refused in `render`.

## Risks / Trade-offs

- [Effect queue lost on restart] → Jobs live in memory like core mirrors; the extension's sweep timer re-queues anything not confirmed by a `git.pushed`.
- [A WIT change rebuilds every extension] → Interfaces are additive; existing components keep running unchanged.
- [Leases kept by the extension can go stale if events are missed] → Same as core: a stale lease is refused by GitHub and reported as diverged; nothing is overwritten.
- [Operators forget to grant egress] → The Mirrors card shows `egress_denied` with the `forge.cue` line to add.

## Migration Plan

1. Ship host capabilities with core mirrors still running.
2. Publish Mirrors 0.1.0; list it in `gitops/forge.cue` with egress `github.com:22`.
3. Monorepo `tartan.cue`: replace `mirrors:` with the Mirrors installation in one commit; the key is adopted on first `ssh-key` call.
4. Remove core mirrors (config key, table, worker, route). Rollback before step 4 is reverting the `tartan.cue` commit.

## Open Questions

- Default egress for a deployment with no grant: none, or GitHub on port 22?
- Should the Fly machine's network egress rules be generated from the same grants?
- Should Tartan CI (rawkode-academy#2058) use the same `git-push` effect?
