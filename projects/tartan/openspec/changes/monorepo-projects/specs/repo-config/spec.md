## ADDED Requirements

### Requirement: The evaluator takes CUE language v0.18
The forge SHALL evaluate modules that declare `language: version` up to `v0.18.0`, as the `cue` command v0.18 does. A module that declares a newer version SHALL be refused, with a problem naming the version.

#### Scenario: Monorepo language version
- **WHEN** `cue.mod/module.cue` declares `language: version: "v0.18.0"` and the root holds a `package tartan`
- **THEN** the configuration evaluates

### Requirement: A project's configuration
The forge SHALL unify all `*.cue` files declaring `package tartan` in the project's root directory with any `projects` defaults in the repository's root `package tartan`. It SHALL use the repository's `extensions` shape, validation and evaluation in the same module. The root's `projects` field SHALL be excluded from repository settings. A project with neither a package nor defaults SHALL have empty settings.

#### Scenario: Defaults for every project
- **WHEN** the root `tartan.cue` sets `projects: extensions: "issues.tartan.rawkode.academy": issues.#Extension & {settings: properties: {}}`, and no project has its own package
- **THEN** every project installs Issues

#### Scenario: A project adds to the defaults
- **WHEN** `projects/rawkode.chat/tartan.cue` declares `package tartan` and adds Kanban
- **THEN** rawkode-chat installs Issues from the defaults and Kanban from its own package

#### Scenario: A project contradicts a default
- **WHEN** the defaults set a concrete Issues version and a project's package sets another
- **THEN** that project's configuration is refused as a CUE conflict, and the other projects are applied
