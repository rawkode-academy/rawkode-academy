# AGENTS.md

Guidance for coding agents working on Dern. Read [README.md](README.md) for
the design, the trust model and the CLI; this file covers how to work on it.
Dern lives in `projects/dern` of the Rawkode Academy monorepo; the root
`AGENTS.md` and `CLAUDE.md` apply too.

## What Dern is

A prototype, post-quantum, end-to-end encrypted password and secrets manager
that uses atproto spaces for identity, sharing and sync. Item types and
environments are CUE, evaluated purely in memory via `dern-cue-bridge`. It is a security
product: treat every change to crypto, records, membership, rotation,
pairing or `view::build` as security-sensitive.

## Layout

A Cargo workspace (edition 2024, MSRV 1.91, resolver 3). Hexagonal: the core
is sans-IO and the other crates are adapters for its ports.

| Path | What it holds |
| --- | --- |
| `crates/dern-core` | Domain model, crypto, records, state machines (`pairing`, `rotation`, `device`), ports (`ports.rs`, in-memory adapters in `ports/memory.rs`), the `Engine` and `view::build`. No IO. Scenario tests in `src/engine/tests.rs`, property tests in `tests/properties.rs`. |
| `crates/dern-atproto` | PDS sessions (OAuth with DPoP in `oauth.rs`; account password for the devnet), DID resolution, spaces transport (`Directory`, `Publisher`, `VaultTransport`). `tests/devnet.rs` runs only with `DERN_DEVNET`. |
| `crates/dern-store` | The keyring, sealed by a passphrase or a device key (the Android Keystore), and the Turso `TrustStore`. |
| `crates/dern-pairing` | Pairing tickets, `PairingChannel` (a mailbox on the PDS, or in memory) and the pairing drivers. |
| `crates/dern-cue-bridge` | Minimal audited C-ABI boundary (`unsafe_code = "deny"`) over Go's `cue/load` `Config.Overlay` evaluator. Evaluates modules purely in memory without touching disk. |
| `crates/dern-cue` | CUE `Evaluator` (`unsafe_code = "forbid"`), core types, the pull/push working copy. |
| `crates/dern-mobile` | The client behind the Android app, bound with UniFFI (`DernClient`). Evaluates items with `dern-cue-bridge`, whose Go bridge it links as a shared library on Android (`build.rs`). Allowed generated unsafe code only in UniFFI's scaffolding (`unsafe_code = "deny"`). |
| `android/` | Kotlin and Compose app over `dern-mobile`. `scripts/android.sh` builds the APK; the hand-written `.github/workflows/dern-android.yml` runs it on GitHub's Ubuntu runners, which carry the SDK and NDK. |
| `crates/dern-cli` | The `dern` binary (package name `dern`); one module per command group in `src/commands/`. |
| `lexicons/` | atproto lexicons for `academy.rawkode.dern.*` records and the vault space type. Keep in sync with `dern-core` record types; republish with `scripts/publish-lexicons.sh` when they change. |
| `specs/` | Quint models of membership, pairing and rollback, each with an attacker. |
| `fuzz/` | `cargo-fuzz` targets: `parsers`, `pairing`, `bundle`, `view`, `items`. |
| `devnet/` | Local PLC plus two PDSes with spaces (`@atproto/dev-env`, Node 24+). |
| `scripts/` | `quint.sh` (model checks), `fuzz.sh` (every fuzz target), `devnet.sh` (devnet tests, walkthrough and OAuth check), `e2e.sh` (CLI walkthrough on a running devnet, password sign-in) and `oauth-e2e.mjs` (OAuth sign-in on a running devnet, approved with Playwright). |
| `env.cue` | cuenv tasks and CI pipelines. The workflows in the repository's `.github/workflows/dern-*.yml` are generated from it. |

## Build, test and check

Building needs a Rust toolchain and Go, because `dern-cue-bridge` compiles CUE's Go
evaluator. `flake.nix` gives a shell with both, built on the repository's
shared `flakes/rust` and `flakes/node`, and `nix build .#dern` builds the
`dern` binary. cuenv enters that shell for every task.

The flake builds `dern-cue-bridge`'s Go bridge as its own derivation (`.#cue-bridge`),
because the Nix sandbox has no network for `go build`. Its `go.mod` and `go.sum`
pin `cuelang.org/go`, so when Go dependencies are bumped, set
`cueBridgeVendorHash` in `flake.nix` to `lib.fakeHash`, run
`nix build .#cue-bridge` and copy in the hash Nix reports.

CI runs the cuenv pipelines in `env.cue`: `pullRequest` and `default` run
`fmt`, `clippy`, `test`, `deny`, `quint` and `build`; `devnet` and `fuzz` run
as their own jobs; `advisories` runs `deny` daily. Run the first three before
every commit:

```sh
cuenv task fmt        # cargo fmt --all --check
cuenv task clippy     # cargo clippy --workspace --all-targets -- -D warnings
cuenv task test       # cargo test --workspace
```

When the change touches the protocols or parsers, also run the relevant
slower layers:

```sh
cuenv task quint                       # scripts/quint.sh 10000, with Quint from npm
scripts/fuzz.sh 120 view               # or parsers, pairing, bundle, items; all by default
```

`fuzz.sh` runs on the stable toolchain with `RUSTC_BOOTSTRAP=1` and without
the address sanitizer, which stable rustc can't link. Dern forbids unsafe
code, so coverage-guided fuzzing still catches panics and logic errors.

Devnet integration and the end-to-end CLI walkthrough:

```sh
cuenv task devnet     # scripts/devnet.sh: starts a devnet, runs all three, restarts it before the walkthrough
```

Or by hand:

```sh
(cd devnet && npm install && npm start) &      # writes devnet/devnet.json
DERN_DEVNET=$PWD/devnet/devnet.json cargo test -p dern-atproto --test devnet -- --nocapture
cargo build -p dern && scripts/e2e.sh devnet/devnet.json
node scripts/oauth-e2e.mjs devnet/devnet.json   # OAuth sign-in in a headless browser
```

`e2e.sh` needs `jq` and a fresh devnet. `oauth-e2e.mjs` uses the devnet's
`dave` account, which only ever signs in with OAuth. It drives a Chromium:
`DERN_CHROMIUM`, else `chromium` or `google-chrome` on `PATH` (`devnet.sh`
looks), else one from `npx playwright install chromium`. The devnet uses npm and its own
`node_modules`; it is left out of the repository's Bun workspace.

## Code conventions

- rustfmt defaults with `max_width = 100`. Lints are `clippy::pedantic`,
  `missing_docs` and `unsafe_code = "forbid"`, all warnings denied in CI.
  Every public item needs a doc comment. Don't add `#[allow]` without a
  comment saying why.
- Keep `dern-core` sans-IO. Network, disk and time go behind a trait in
  `ports.rs`, with an in-memory implementation for tests.
- Multi-step protocols are pure `StateMachine`s that return effects for a
  driver to run. Test them without IO.
- Everything a PDS returns is untrusted. New record kinds or acceptance rules
  go through `view::build` and get a scenario test with a malicious network,
  plus a property test or fuzz coverage for any parser.
- When changing a modelled protocol, update the matching Quint spec and keep
  its must-fail check failing.
- Add workspace dependencies in the root `Cargo.toml` and use
  `foo.workspace = true` in crates.
- The pre-1.0 post-quantum crates (`ml-dsa`, `x-wing` and the `ml-kem`
  inside it) are pinned with `=`. Bump them only by editing the pin, and
  only if `crates/dern-core/tests/kat.rs` still passes unchanged: a changed
  known answer means existing envelopes or recovery kits may stop opening.
- `deny.toml` configures `cargo deny check advisories sources licenses`,
  which CI runs on every pull request, on `main` and daily. Justify any `ignore` entry.
- Prose in docs and comments is plain British English in short sentences.
  Update README.md when behaviour, the trust model or the CLI changes.

## Commits

- Conventional Commits. Types in use: `feat`, `fix`, `test`, `ci`, `docs`,
  `chore`. The scope is `dern/` plus the crate without its `dern-` prefix
  (`dern/core`, `dern/cli`, `dern/atproto`, `dern/store`, `dern/pairing`,
  `dern/cue`, `dern/mobile`; `dern/android` for the app), or `dern` alone. Mark breaking changes with `!`.
- Subject in the imperative, lower case, no trailing full stop. Bodies, when
  needed, explain what changed and why, in prose or short bullets.
- One logical change per commit.
- No AI co-author or attribution trailers in commits or pull requests.
- The repo uses git (there is no `.jj`). History from before the move, in
  rawkode/dern, is kept: its pull request numbers read `rawkode/dern#N`.
