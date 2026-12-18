## 1. Host capabilities

- [ ] 1.1 WIT: `secrets` interface (`ssh-key`, `forget`), `git` interface (`refs`), `effects.git-push`, `git.pushed` event payload; additive to `tartan:ext@0.1.0`
- [ ] 1.2 Manifest permissions `secrets`, `git.read`, `git.push` and `egress` entries; publish-time import ⊆ permissions check
- [ ] 1.3 `forge.cue`: `extensions: "<id>": egress: [...]`; move `mirrors: known_hosts` to top-level `known_hosts` (accept both for one release)
- [ ] 1.4 Host: secrets under `ext/<installation id>/<name>` in the `SecretStore`; delete on uninstall; adopt core `mirrors/<repo id>/<name>` keys once
- [ ] 1.5 Host: egress matcher (manifest ∩ deployment), `egress_denied`
- [ ] 1.6 Host: push job queue on the existing engine from `mirror.rs` (bare cache, strict host keys, per-ref `--force-with-lease`, porcelain parsing); deliver `git.pushed`
- [ ] 1.7 Host: `git.refs` from the Git host, refused in `render`/`provide-context`
- [ ] 1.8 `sdk/` `tartan-ext` helpers and docs for the new interfaces
- [ ] 1.9 Tests: secrets isolation and adoption; egress allow/deny matrix; push through the fake-ssh shim (first push, force-pushed rewrite, lease refused, deletion); refs listing

## 2. Mirrors extension

- [ ] 2.1 `extensions/mirrors`: settings schema and validation in `init`
- [ ] 2.2 `on-event(ref.updated)` → `git-push` per mirror with leases; `on-event(git.pushed)` records results idempotently by job
- [ ] 2.3 Sweep timer every 10 minutes with `git.refs`
- [ ] 2.4 Mirrors card (`repo.sidebar`) with state and copyable deploy key; `status` tool; `mirror.*` events
- [ ] 2.5 e2e suite: install from `tartan.cue`, push, diverge, prune off/on, egress denied
- [ ] 2.6 Publish module; list in `gitops/forge.cue` with egress `github.com:22`

## 3. Switch and remove core mirrors

- [ ] 3.1 Monorepo root `tartan.cue`: install Mirrors in place of `mirrors:`; confirm the public key matches the one on GitHub
- [ ] 3.2 Remove `mirrors` from `tartan-config`, `repo_mirrors` and `RepoMirrorsQuery`, the gateway worker, `/-/mirrors` route and the core Mirrors section on the overview
- [ ] 3.3 Remove key adoption once deployed

## 4. Docs and verification

- [ ] 4.1 Nimbus docs: Configuration (Mirrors extension), Deploying (egress grants, known hosts, secrets key), Extensions (secrets, egress, git push, refs)
- [ ] 4.2 Run scripts/e2e.sh
