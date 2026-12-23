## Why

CI builds the same Nix packages again and again, or keeps them in a cache with an account and a token of its own. A repository's packages belong beside its code and images, under the same access rules.

## What Changes

A repository installs Nix cache and has a binary cache at `/-/nix/<repository>`:

```cue
extensions: "nix-cache.tartan.rawkode.academy": version: "0.1.0"
```

- **Any Nix client works as it is**: `nix copy` pushes, substituters fetch, with a Tartan access token in netrc where one is needed.
- **The forge signs.** Each repository has an Ed25519 key in a key service. Machines that push hold no key.
- **Core moves files for extensions.** A manifest's `files` declares addresses; the gateway checks access, streams, hashes and redirects. The extension only checks descriptions. Other package formats can use the same.

## Capabilities

### New Capabilities
- `extension-files`: files that extensions keep in the forge's bucket.
- `nix-cache-extension`: the first-party Nix cache extension.

## Impact

- WIT: none. The gateway calls a tool the extension already has to declare.
- Code: `files` in `tartan-extensions`; `crates/tartan/src/extension_files`; new `extensions/nix-cache`.
- Dependencies: `zstd` and `liblzma`, to measure what is inside an archive.
- Docs: Nix cache, Extensions, Access.
