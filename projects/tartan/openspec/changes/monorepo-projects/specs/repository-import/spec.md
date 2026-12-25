# Spec Delta

## Purpose
Importing a GitHub repository into the forge: its code, the configuration that installs Issues, and its issues.

## ADDED Requirements

### Requirement: A CUE module is configured without touching cue.mod
When importing issues from a source without `tartan.cue`, the importer SHALL commit one on `main` to install Issues. Existing CUE modules and other packages, including cuenv's `env.cue`, SHALL be accepted. For an existing module the importer SHALL preserve `cue.mod/` and spell out the Issues `id`, `version` and `settings` in `tartan.cue` without importing a module.

#### Scenario: cuenv monorepo
- **WHEN** a repository whose root holds `cue.mod/module.cue` (language v0.18.0) and `env.cue` declaring `package cuenv` is imported with its issues
- **THEN** one commit adds `tartan.cue` installing Issues, `cue.mod/module.cue` is unchanged, and the issues are imported

### Requirement: Imported issues belong to no project
An import SHALL put every issue in the repository's own Issues installation, with no project, whatever projects the repository has. People SHALL file issues into projects afterwards by moving them (see `issues-extension`).

#### Scenario: Monorepo import
- **WHEN** a repository with 76 projects is imported with its issues
- **THEN** all its issues are in the repository's Issues, none in a project's
