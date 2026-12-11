# Proposal

## Why

Tartan is meant to be monorepo native: a repository that is a cuenv module with many `#Project`s should treat each project as a first-class part of the forge, with its own issues, extensions and pages. Today the forge knows nothing about projects. Extensions install only on a whole repository. Issues keeps an optional `project` root path that no one checks and import never sets. The rawkode-academy monorepo (76 cuenv projects) can't even be configured yet, because the forge's CUE evaluator (CUE v0.16) refuses the module's `language: version: "v0.18.0"`.

## What Changes

- The forge's CUE evaluator moves to cuengine 0.88.1 (CUE v0.18) from cuenv's `0.88.1` tag. The Rust toolchain moves from 1.98.1 to 1.100, which that version needs.
- **Project discovery**: on each push to `main`, the forge finds the repository's cuenv projects. A project is a directory whose `package cuenv` instance has a concrete `name` (cuenv's `#Project.name!`). The result is a project graph of names and root paths, recorded as an event when it changes.
- **Per-project configuration**: a `package tartan` in a project's directory configures that project. The root `package tartan` may give every project defaults under `projects`, and each project's own package is unified on top of them.
- **Project-scoped installations**: an extension can be installed on a project. It gets its own installation (actor and database) next to the repository's own installations. Project installations are called through `…/projects/<name>/extensions/<id>/…`, and they receive the project in their call context.
- **Web, project focused**: a repository with two or more projects is shown project first. Its landing page lists the projects, each project has its own overview (README, code tree at its root path, its extensions' tabs) under `/<repo>/-/p/<name>`, its extension pages are under `/<repo>/-/p/<name>/x/<ext>/…`, and a switcher moves between projects and the repository's own installations. A repository with one project or none looks as it does today.
- **Issues across projects**: a person with write access can move an issue from one project's Issues installation to another's, or to and from the repository's. The forge copies the issue with its comments, then closes the original with a link to the copy.
- **Import**: importing a repository that is already a CUE module (a cuenv monorepo) no longer fails. The import commits a `tartan.cue` that imports nothing, and leaves `cue.mod/` alone. Imported issues go to the repository's Issues with no project, and people move them into projects themselves.

## Capabilities

### New Capabilities
- `monorepo-projects`: discovering a repository's cuenv projects, the project graph, and how projects are named and addressed in the API and web.
- `repository-import`: importing a GitHub repository's code and issues, including repositories that are already CUE modules; imported issues belong to no project.

### Modified Capabilities
- `repo-config`: the evaluator accepts CUE language v0.18.0; a project directory's `package tartan` and the root's `projects` defaults configure a project.
- `config-reconciliation`: a push to `main` applies each project's configuration as well as the repository's.
- `extension-installations`: installations may belong to a project; they are listed and called through the project.
- `issues-extension`: issues can be moved between installations of the same repository.

## Impact

- Code: `crates/tartan-config` (evaluator bump, project discovery, per-project evaluation through cuengine's `unify`), `crates/tartan-forge/src/actors/{repo,installations,extension}.rs` (project graph, project-keyed installations), `crates/tartan/src/{extension_routes,import}` (project routes; import for CUE modules, already in this change's first PR), `extensions/issues` (export/import for moves), `web/` (project-focused landing, overview, routes, switcher).
- APIs: new `GET …/repos/<repo>/projects` and `…/projects/<name>/extensions/…` routes. Existing repository routes are unchanged.
- Extension contract: the call context gains an optional `project` `{name, root}`. Existing extensions keep working without reading it.
- Dependencies: cuengine changes from crates.io to a git dependency, and the Rust toolchain goes to 1.100 (rust-toolchain.toml, Dockerfile, CI).
- Deployment: to evaluate cuenv projects, the forge's registry must serve the `github.com/cuenv/cuenv` module versions that repositories pin. Operators add them to `modules` with a `registry.cue.works` source.
