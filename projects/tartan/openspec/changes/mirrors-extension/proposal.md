## Why

Push mirrors (rawkode-academy#2078) keep a repository's GitHub copy in sync, but they are built into the forge: a `mirrors:` key in `tartan.cue`, a `repo_mirrors` table in the repository actor, and a worker in the gateway (`crates/tartan/src/mirror.rs`). They are there only because extensions cannot hold keys, reach the network or list refs. Sync should be an extension a repository installs, like Issues, and the capabilities it needs should be safe for any extension to use: secrets that never enter WebAssembly, and outbound Git that reaches only hosts on an allow list.

## What Changes

- **Secrets for extensions**: a `secrets` interface in the `tartan:ext` world. An extension asks for an SSH key by name and gets the public key; the host makes and keeps the private key in the forge's `SecretStore`, scoped to the installation. Private keys never enter the component.
- **Outbound Git push, behind an egress allow list**: a `git-push` effect the host runs in the background with the existing push engine, reporting back as a `git.pushed` event. The host pushes only to hosts in both the extension's manifest `egress` list and the deployment's grant for that extension in `forge.cue`. Nothing else in the world reaches the network.
- **Refs for extensions**: `git.refs` lists the installation repository's branch and tag heads, for catch-up sweeps.
- **Mirrors extension** (`mirrors.tartan.rawkode.academy`): mirrors configured in its installation settings, pushes on `ref.updated`, sweeps on a timer, keeps leases and status in its own tables, and renders a Mirrors card with each deploy key.
- **BREAKING** for repositories using core mirrors: the `mirrors` key in `tartan.cue` is removed. Repositories install the Mirrors extension instead; existing keys carry over so deploy keys keep working.
- Access stays SSH deploy keys only.

## Capabilities

### New Capabilities
- `extension-secrets`: SSH keys made and kept by the host for an installation, exposed to the component only as public keys.
- `extension-egress`: the egress allow list and the `git-push` effect, `git.pushed` event and `git.refs` read built on it.
- `mirrors-extension`: the first-party Mirrors extension.

### Modified Capabilities
- None in the specs: core push mirrors (#2078) were never specified, so their removal is a code change listed under Impact.

## Impact

- WIT: `wit/tartan.wit` gains `secrets` and `git` interfaces and the `git-push` effect (additive; existing components keep running).
- Code: `tartan-forge` (extension host, kernel caps, permissions check at publish), `tartan` (push engine moves behind the effect; gateway mirror worker, `/-/mirrors` route and `repo_mirrors` removed), `tartan-config` (`mirrors` key removed from `tartan.cue`; `extensions: <id>: egress` and `mirrors: known_hosts` in `forge.cue`), `sdk/` (`tartan-ext` helpers), `extensions/mirrors`.
- Deploy: `gitops/forge.cue` lists the Mirrors module and grants it egress to `github.com:22`; the monorepo's root `tartan.cue` installs it.
- Docs: Configuration (Push mirrors → Mirrors extension), Deploying (egress, known hosts, secrets), Extensions (secrets, egress, git push).
