## ADDED Requirements

### Requirement: A repository is a Nix binary cache
With the extension installed, an unmodified Nix client SHALL be able to push packages to `/-/nix/<repository>` and fetch them, compressed with zstd, xz or not at all.

#### Scenario: Push and fetch
- **WHEN** a machine pushes a package with `nix copy` and another one trusts the cache's key
- **THEN** the other one fetches it with everything it needs

#### Scenario: Package on cache.nixos.org
- **WHEN** a pushed package needs one that `cache.nixos.org` has
- **THEN** that one is not uploaded

### Requirement: Descriptions match their archives
The extension SHALL refuse a `.narinfo` whose store path, NAR hash, NAR size or compression is not that of its archive, and SHALL write the served one from what was measured.

#### Scenario: Wrong size
- **WHEN** a `.narinfo` gives another `NarSize` than the archive has
- **THEN** it is refused with 400

### Requirement: The cache signs its packages
Every served `.narinfo` SHALL carry a signature, by the repository's key, of the fingerprint Nix checks. Signatures the client made SHALL be kept.

#### Scenario: Key not trusted
- **WHEN** a client that doesn't trust the key fetches a package
- **THEN** Nix refuses it
