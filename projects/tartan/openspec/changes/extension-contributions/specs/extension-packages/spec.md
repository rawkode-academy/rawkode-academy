# Spec Delta

## MODIFIED Requirements

### Requirement: Packages come from synced modules
For each synced module holding a `tartan.json`, the forge SHALL check that the manifest targets `tartan:ext@0.2.0`, that its `contributes` fits the slot catalogue (spec: extension-contributions), that its version equals the module's, that the migrations match the manifest's list in order, and that the component fits the world, and SHALL register the package under its id, version and the module's digest, recording `package.published`. A module that fails these checks SHALL not be available.

#### Scenario: Register
- **WHEN** the Issues module v0.7.0 is synced
- **THEN** `issues.tartan.rawkode.academy@0.7.0` is available and the forge's log gains `package.published`

#### Scenario: Not a component
- **WHEN** a module's `component.wasm` is not WebAssembly
- **THEN** its package is not available and the sync reports why

#### Scenario: Older world
- **WHEN** a module's manifest targets `tartan:ext@0.1.0`
- **THEN** its package is not available
