## ADDED Requirements

### Requirement: Extensions get SSH keys without the private key
The `tartan:ext` world SHALL provide a `secrets` interface with `ssh-key(name) -> result<string, error>` and `forget(name)`. `ssh-key` SHALL return an `ssh-ed25519` public key line, making an Ed25519 key the first time `name` is asked for and returning the same key afterwards. The private key SHALL be kept by the host in its `SecretStore` and SHALL NOT be passed to the component through any interface.

#### Scenario: First and second request
- **WHEN** an installation calls `ssh-key("github")` twice
- **THEN** both calls return the same `ssh-ed25519` line

#### Scenario: Forgotten key
- **WHEN** an installation calls `forget("github")` and then `ssh-key("github")`
- **THEN** a different public key is returned

### Requirement: Secrets belong to one installation
The host SHALL store an installation's secrets under `ext/<installation id>/<name>`. Another installation, of the same or another extension, SHALL NOT be able to read, use or forget them. Uninstalling SHALL delete the installation's secrets.

#### Scenario: Same name, two repositories
- **WHEN** the Mirrors installations of two repositories each call `ssh-key("github")`
- **THEN** they get different keys

### Requirement: Secrets need a permission
A component that imports `secrets` SHALL declare the `secrets` permission in its manifest, or publishing SHALL be refused. `secrets` calls SHALL be refused with `denied` during `render` and `provide-context`.

#### Scenario: Undeclared import
- **WHEN** a module imports `secrets` without the permission
- **THEN** publishing is refused
