## Why

A repository should list its mirrors in its own CUE file and have everything else follow. Push mirrors (rawkode-academy#2078) nearly do that, but they are built into the forge because extensions cannot hold keys or push Git. Syncing should be an extension a repository installs, like Issues.

## What Changes

A repository installs Mirrors and lists where it is copied to:

```cue
extensions: "mirrors.tartan.rawkode.academy": {
	version: "0.1.0"
	settings: mirrors: {
		github: {
			url:  "git@github.com:acme/web.git"
			push: "force-with-lease"
		}
		backup: {
			url:  "git@gitlab.com:acme/web.git"
			push: "force"
		}
	}
}
```

- **Network access comes from that list.** The hosts in the mirror URLs are the only ones the installation can reach. Nobody writes an egress list.
- **Each mirror says which branches it copies.** Only the default branch unless `branches` lists others, such as `["main", "release/*"]`. Tags of commits on those branches go along.
- **Each mirror says how it is pushed.** `push: "fast-forward"` (the default) only moves branches forward and rejects conflicts. `push: "force-with-lease"` also copies rebases and deletions, unless someone else changed the branch on the mirror. `push: "force"` makes the mirror an exact copy.
- **Tartan makes the deploy key**, as it does today. The private key never enters WebAssembly.
- **BREAKING**: the core `mirrors:` key in `tartan.cue` goes away, along with `force` and `prune`. Existing deploy keys carry over.

## Capabilities

### New Capabilities
- `extension-git-push`: deploy keys and Git pushes for extensions, limited to the hosts their configuration names.
- `mirrors-extension`: the first-party Mirrors extension.

### Modified Capabilities
- None: core push mirrors were never specified.

## Impact

- WIT (additive): `deploy-key`, `make-deploy-key` and `push` in the `git` import, behind the `push` permission.
- Code: extension host in `tartan-forge`; the push engine in `crates/tartan/src/mirror.rs` moves behind that import; `mirrors` leaves `tartan-config`; new `extensions/mirrors`.
- Config: the monorepo's `tartan.cue` installs Mirrors. `gitops/forge.cue` only lists the module.
- Docs: Configuration, Deploying, Extensions.
