# Tartan

An event-driven Git forge. The backend is Rust on [Rivet Actors](https://rivet.dev); Git hosting and repository storage
are [walgit](https://github.com/tobi/walgit), which keeps repositories in an S3-compatible object store
([RustFS](https://rustfs.com) in development). The web interface (`web/`) is Astro with Vue single-file components and
Panda CSS.

See [Working with agents](docs/src/content/docs/agents.mdx) for hosted MCP access, Git clone instructions and same-repository draft pull requests.

## Architecture

```
git CLI ──► walgit ──► object store (packs, WAL, CAS manifest)
               │ ref events (signed webhook, at least once)
               ▼
browser ──► tartan gateway ──► actors on Rivet, each with its own SQLite
                                 forge ─ group ─ repo      subscribers
                                   │      │       │            ▲
                                   └──────┴───────┴─ outbox ───┘  (events, in order per source)
```

- **Tiers are actors.** `forge` (one per forge id), group and `repo` actors each own a Rivet SQLite database. The
  forge holds one tree: groups hold groups and repositories to any depth, and every node is addressed by its path
  (`acme/platform/api`) under `/-/api/tree/<path>`, with a repository's resources after `/-/`. Each node keeps its
  open-issue count, rolled up from its children.
- **Everything is an event.** Every change appends an event to the changing actor's log in the same transaction. Each
  actor's outbox delivers events matching a subscriber's pattern (`repo.*`, `ref.>`, `>`) to the subscriber actor,
  in order per source and at least once; subscribers deduplicate on `(source, seq)`.
- **Git is walgit's job.** Tartan creates repositories through walgit's API and turns walgit's ref events into
  `push.accepted` and `ref.updated` events on the repository actor. People push with their Tartan access token:
  `git -c http.extraHeader="Authorization: Bearer <token>" push …`; the gateway checks it and forwards the push with
  the forge's own walgit token, naming the account so walgit records who pushed. Locally walgit's event bridge wakes on a 1 s
  sweep; in production, point the object store's bucket notifications at walgit's `/_events/notify`.
- **Extensions.** Packages arrive as CUE modules that the deployment configuration lists and the forge syncs into its
  own registry. Extensions are installed and configured only by the CUE package `tartan` committed at a repository's
  root, applied on each push to `main`; `…/extensions/<id>/tools/<tool>`,
  `…/render/<contribution>` and `…/actions/<action>` call an installation, as the signed-in person or token.
  Extensions declare the UI they contribute (pages, slots of the forge's slot catalogue, actions, commands) in their
  manifest; `GET /-/api/tree/<path>/-/contributions` lists it for the caller, and views are `tartan-ui@2` documents
  (`sdk/tartan-ui.schema.json`).
- **Identity.** People sign in with an OpenID Connect provider that the deployment configuration lists, and each
  becomes a forge account (`acct_…`). They can link one ATProto account in Settings, which lets them sign commits with
  `tt` as its DID. The deployment configuration's `owners` administer the forge, `readers` decides who else may read,
  and `participants` who may open issues, comment and decide reviews assigned to them. Scripts use access tokens (`tt token create`, or
  `tt admin token create` for an owner). Commits are signed with `tt` as records in the signer's own ATProto
  repository, and the forge verifies them against a repository's signing rule.
- **Docs and specs.** `docs/` is the Nimbus documentation site; `openspec/` holds the specs and changes.
- **Placement.** The forge actor maps `group/<path>` or `repo/<path>` to a Rivet pool. New actors for that target
  are created in the pool, so a large group or repository runs on its own machines while staying part of the forge.

## Goals

### Goal 1: the forge core

1. Forge, group and repo actors with their own SQLite, in a tree of any depth created through the HTTP API. **Done.**
2. Every change is an event; subscribers receive matching events in order per source, at least once. **Done.**
3. Ref events from the Git host become forge events exactly once per `(seq, ref)`, behind a signed webhook. **Done**
   against walgit's documented event contract.
4. Placement puts a group's and a repository's actors in a named pool. **Done.**
5. `git clone`, `fetch` and `push` through walgit on RustFS, with the real webhook, and a clone from a second walgit
   host with an empty cache. **Done.**

### Goal 2: WASM extensions

Extensions are WebAssembly components of the `tartan:ext@0.2.0` world (`wit/tartan.wit`).

1. A wasmtime host for the world: guarded SQL against the installation's database, migrations, configuration,
   clock and randomness, buffered effects, and fuel, memory and time limits per call. **Done:** the Issues
   component creates, lists and renders issues on it.
2. Packages in object storage and installations on a repository, each an `extension` actor with its own SQLite;
   tools, render and actions over the API. **Done:** Issues is published, installed on a repository and used over
   HTTP. Packages are immutable per `id@version`.
3. `on-event` subscriptions and `effects.emit` through the outbox. **Done:** an installation receives the events of
   its repository that match its manifest's `subscribe` patterns, once each and in order; an event the extension
   fails is kept as a dead letter and does not block the next; what it emits (`x.<extension>.<type>`) reaches the
   forge's subscribers. `extensions/fixture` is the test extension.

4. Extensions working together on a repository. **Done:** every package installs on repositories
   (`storage.scope: "repo"`). An installation receives matching events from its repository and from the other
   extensions installed on it, including what they emitted before it subscribed. The `calls` import reaches
   another installation's tool on the same repository as the same principal, if the manifest's
   `permissions.calls` names it. A manifest's `requires` names extensions the same configuration must install.

Extensions can [notify people through events](docs/src/content/docs/events.mdx). For instance, Reviews
sends a link to the assigned reviewer and lets the requester know when a decision arrives.
The separate `notify` host import and why-notes still return `unavailable`. Gates need a pre-receive
hook in walgit. Group and repository membership are still pending.

### First-party extensions

| Extension | Installs on | Does |
| --- | --- | --- |
| `extensions/issues` (`issues.tartan.rawkode.academy`) | a repository | numbered issues with typed properties from `tartan.rawkode.academy/types`; emits `x.issues.tartan.rawkode.academy.issue.created` and `.updated` snapshots |
| `extensions/kanban` (`kanban.tartan.rawkode.academy`) | a repository | boards for the repository or a project, with columns, lanes and groups from Issues' properties; cards follow Issues' snapshots, and moving one calls Issues' `update`; requires Issues |
| `extensions/openspec` (`openspec.tartan.rawkode.academy`) | a repository | [Browse specs, proposals and archived changes](docs/src/content/docs/openspec.mdx) on the default branch |
| `extensions/adr` (`adr.tartan.rawkode.academy`) | a repository or project | [Browse architecture decision records](docs/src/content/docs/decisions.mdx) with each record's status, owners and date |
| `extensions/reviews` (`reviews.tartan.rawkode.academy`) | a repository or project | assign a branch tip to a reviewer, discuss it and record a decision that expires on a push |
| `extensions/delivery` (`delivery.tartan.rawkode.academy`) | a repository or project with Issues | [plan and claim work](docs/src/content/docs/delivery.mdx), follow linked reviews and report checks, deployments and rollbacks |
| `extensions/cuenv-build` (`cuenv-build.tartan.rawkode.academy`) | a repository or project running [Tartan CI](docs/src/content/docs/ci.mdx) | [every CI run](docs/src/content/docs/cuenv-build.mdx), queued, running, failed or passed, with each attempt and why it failed |
| `extensions/pulls` (`pulls.tartan.rawkode.academy`) | a repository | [pull requests](docs/src/content/docs/pulls.mdx): propose a branch, follow its pushes and land it by rebase, squash or fast-forward |
| `extensions/releases` (`releases.tartan.rawkode.academy`) | a repository or a project | [releases](docs/src/content/docs/releases.mdx): a version, notes written from its commits, a Git tag and the files that go with it |
| `extensions/mirrors` (`mirrors.tartan.rawkode.academy`) | a repository | [mirrors](docs/src/content/docs/mirrors.mdx): copies the branches you name, `main` by default, to other Git hosts after every push |
| `extensions/nix-cache` (`nix-cache.tartan.rawkode.academy`) | a repository | [a Nix binary cache](docs/src/content/docs/nix-cache.mdx): keeps the packages the repository builds, signed, for Nix to fetch |
| `extensions/fixture` (`tartan.fixture`) | a repository | test extension for event delivery |

### Goal 3: the web frontend

Astro, Vue single-file components and Panda CSS against the gateway's API (`web/`). **Done:** the tree of
groups and repositories by path, with a sidebar, open-issue counts and a jump field, a repository's configuration steps, issues with every property type, and Kanban boards with drag and
drop.

### Working with agents

[Connect a client](docs/src/content/docs/agents.mdx) to the forge's hosted MCP server at `/mcp`,
which signs in with OAuth. It exposes repository context, cuenv project
discovery, commit impact, resumable event pages and the installed extensions' tools, alongside
short-lived Git credentials and draft pull requests. Clients that support MCP Events can subscribe
to repository and extension events.

## Layout

| Crate | Holds |
| --- | --- |
| `tartan-forge` | the actors, the event log and outbox, the walgit client and webhook contract |
| `tartan-extensions` | the wasmtime host of the `tartan:ext` world, packages and migrations |
| `tartan` | the binary: the HTTP gateway, the forge's CUE registry and the actor host |
| `tartan-config` | repository and deployment configuration, evaluated natively as CUE |
| `tartan-atproto` | DID, handle and record-proof verification, and the Tartan signature formats |
| `tartan-identity-api` | the identity actor's name and action types, shared by the forge and `tt` |
| `tartan-devnet` | a local ATProto network (PLC directory, PDS, OAuth server, Jetstream) for development and tests |
| `tt` | sign-in, access tokens, Git signing and verification, MCP server and event reader |

## Demo

```sh
WALGIT_BIN=/path/to/walgit REGISTRY_BIN=/path/to/registry CUE_BIN=/path/to/cue scripts/demo.sh
```

Starts RustFS, walgit, a source CUE registry with the types, Issues, Kanban, Reviews, Delivery and Fixture modules, tartan-devnet (a local
ATProto network), the Rivet engine, the gateway and the web interface, then seeds a small tree (`handbook`,
`acme/api` and `acme/platform/gateway`) and, in `acme/api`, a configuration pushed with `git` that installs Issues
with typed properties, Kanban with two boards, Reviews, Delivery, Fixture (which fills every UI slot an extension can contribute to) and a
signing rule, commits signed with `tt` by the devnet's `@alice.test` (the owner) and `@bob.test`, and a dozen issues.
`acme/platform/gateway` gets a small service that installs Issues, Kanban and Fixture.
Open the printed address (`http://127.0.0.1:4321/acme/api` when that port is free) and sign in as `@alice.test`,
as `@carol.test`, a participant who may open issues and comment, or as `@bob.test` for read-only access; the devnet approves at once. Nothing leaves the machine. Ctrl-C stops
everything. State lives in `.dev/demo`; each run starts fresh, and `--keep` reuses the previous one.
`scripts/demo.sh --owner <your DID>` runs against the real ATProto network with you as the owner. See `docs/` (Demo).

## Running

From the monorepo root, run `cuenv sync -A` and change to `projects/tartan`.
`nix develop` provides the tools below. Rustup selects the compiler pinned in
`rust-toolchain.toml`. See `Cargo.toml` for the minimum supported Rust version.

```sh
cargo test --locked -p tartan-config --lib
rustup target add wasm32-unknown-unknown
scripts/e2e.sh routes
```

To start the forge or run the full end-to-end suites, build the patched
`walgit-server` and export its absolute path as `WALGIT_BIN`. Follow the
[local setup guide](docs/src/content/docs/running-locally.mdx#build-the-git-server)
for the same revision, patch and build flags as the `e2e` task in `env.cue`.

```sh
scripts/e2e.sh tests   # workspace tests with dev-identity
scripts/e2e.sh         # checks, tests and suites, including Git
REGISTRY_BIN="$(command -v registry)" scripts/dev.sh
```

A deployed forge needs `TARTAN_CONFIG` listing at least one OpenID provider under `auth: oidc:` and at least one
owner, the provider's `TARTAN_OIDC_<ID>_CLIENT_SECRET` (unless it registers the forge as a public client),
`TARTAN_PUBLIC_URL` (its public `https` origin) and, to let people link ATProto accounts, `TARTAN_OAUTH_KEYS_FILE`
(from `tt admin oauth keygen`); there is no admin token. See `docs/` (Deploying) for every setting, Jetstream's privacy trade-off and the upgrade steps.

Both also need `REGISTRY_BIN` (a CNCF distribution `registry` binary), `cue` (or `CUE_BIN`), `jq`, `wasm-tools` and
the `wasm32-unknown-unknown` target: `scripts/build-extension.sh` builds an extension crate (`extensions/*`, built on
`sdk/rust/tartan-ext`) into a CUE module directory holding its CUE, `component.wasm`, `tartan.json` and its
migrations.

`scripts/rivet-engine.sh` downloads the Rivet engine matching the `rivetkit` crate and verifies its checksum.

## License

The forge (`crates/*`) is AGPL-3.0-or-later (`LICENSE`) and evaluates CUE with [rscue](https://github.com/rawkode/rscue).
The extension SDK (`sdk/`) and the first-party extensions (`extensions/`) are MIT
(`sdk/LICENSE`, `extensions/LICENSE`); they are separate WebAssembly components and do not link the forge.

## Style

[Google's Rust style guide](https://google.github.io/styleguide/rustguide.html), `cargo fmt` with `rustfmt.toml`, and
`cargo clippy --all-targets -- -D warnings`.

When changing public Rust APIs, check the generated documentation from `projects/tartan`.
Run both commands to catch broken links in either feature set.

```sh
RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps
RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps --features tartan/dev-identity,tt/dev-identity
```
