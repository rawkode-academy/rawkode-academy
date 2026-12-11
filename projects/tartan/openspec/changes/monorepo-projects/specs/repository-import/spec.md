# Spec Delta

## Purpose
Importing a GitHub repository into the forge: its code, the configuration that installs Issues, and its issues.

## ADDED Requirements

### Requirement: A CUE module is configured without touching cue.mod
When issues are imported and the source has no `tartan.cue`, the import SHALL commit a `tartan.cue` on `main` that installs Issues, even if the source is already a CUE module. For a source that is already a CUE module, the import SHALL leave `cue.mod/` as it is, and its `tartan.cue` SHALL import no module: it SHALL spell out the values Issues' module would give (`id`, `version` and `settings`). The import SHALL NOT fail because the source is a CUE module, or because it holds other packages such as cuenv's `env.cue`.

#### Scenario: cuenv monorepo
- **WHEN** a repository whose root holds `cue.mod/module.cue` (language v0.18.0) and `env.cue` declaring `package cuenv` is imported with its issues
- **THEN** one commit adds `tartan.cue` installing Issues, `cue.mod/module.cue` is unchanged, and the issues are imported

### Requirement: Imported issues belong to no project
An import SHALL put every issue in the repository's own Issues installation, with no project, whatever projects the repository has. People SHALL file issues into projects afterwards by moving them (see `issues-extension`).

#### Scenario: Monorepo import
- **WHEN** a repository with 76 projects is imported with its issues
- **THEN** all its issues are in the repository's Issues, none in a project's
