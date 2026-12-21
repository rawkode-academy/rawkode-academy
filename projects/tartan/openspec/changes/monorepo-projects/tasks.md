# Tasks

## 1. CUE v0.18 evaluator

- [x] 1.1 Bump rust-toolchain.toml, the Dockerfile's RUST_VERSION and the CI toolchain to 1.100; `cargo clippy --workspace -D warnings` passes
- [x] 1.2 Switch `cuengine` to `{ git = "https://github.com/cuenv/cuenv", tag = "0.88.1" }`, keep `evaluate_module_package` working, and add a tartan-config test that a module declaring `language: version: "v0.18.0"` evaluates and `v0.99.0` is refused with the version named
- [x] 1.3 Build the container image (CI's image job, PR 1913) (`docker build projects/tartan`) to confirm the Go bridge builds with Go 1.26

## 2. Project discovery

- [x] 2.1 Add a discovery loader to tartan-config that walks every `*.cue` file and `cue.mod/` within 4,000 files / 2,000 dirs / 32 MiB, skipping `node_modules` and `.git`; unit tests cover the limits
- [x] 2.2 Evaluate `package cuenv` recursively with `export_paths: ["name"]` and `instance_failures: Skip`, returning projects (name, root) plus per-directory problems; test with a fixture of a `#Base` root, two projects, one broken directory and one duplicate name
- [x] 2.3 Validate names against `[a-z0-9][a-z0-9._-]{0,99}` and drop duplicates with a report; unit tests
- [x] 2.4 Add the `projects` table to the repository actor, run discovery on a push to `main` only when `*.cue` or `cue.mod/` changed, and record `projects.changed` (added/removed/moved) or `projects.refused`; e2e test pushes, moves and removes a project

## 3. Project configuration and installations

- [x] 3.1 Evaluate each project's configuration: its own `package tartan` unified with the root's `projects` field (cuengine `unify`), and exclude `projects` from the repository's own configuration; tests for defaults, additions and a conflicting version
- [x] 3.2 Migrate `installations` to a `(project, extension_id)` key with `''` for the repository, in one transaction; existing rows become the repository's (no pre-migration database test: the forge has no harness for an actor's old schema at start)
- [x] 3.3 Reconcile each project after the repository, recording `extension.*`, `config.applied` and `config.refused` with the project; a refused project doesn't block others (e2e)
- [x] 3.4 Disable a removed project's installations and enable them again when the name returns (e2e)
- [x] 3.5 Pass `project: {name, root}` in the call context, and scope subscriptions so a project's Kanban hears only its project's Issues (e2e with Issues + Kanban in two projects)

## 4. API and web

- [x] 4.1 Add `GET …/-/projects`, `GET …/projects/<name>` and the `…/projects/<name>/extensions/…` tool, render and action routes with the same statuses as repository routes; gateway tests
- [x] 4.2 Add the project switcher (with a "Repository" entry), `/-/p/:project` overview (README, code tree at the root path) and `/-/p/:project/x/:ext/…` pages; vitest for routing
- [x] 4.4 Make a repository with two or more projects project focused (projects in the sidebar tree by cuenv group, each with its tabs; the repository keeps its overview; tabs from the current project); one project or none stays as today; vitest with 0, 1 and 3 projects in the sandbox
- [x] 4.3 Issues needs no project argument in a project installation (its own database); the legacy root-path argument stays for the repository

## 5. Moving issues

- [x] 5.1 Add Issues `export`, and let `import` assign the next number when none is given; bump Issues' version and list old and new versions in gitops/forge.cue; extension tests
- [x] 5.2 Add the gateway move (export → import → comment + close, idempotent through a `movedFrom` marker) and `issue.moved`; e2e covers success and a target without Issues
- [x] 5.3 Add a Move action to the issue page for writers; vitest

## 6. Import

- [x] 6.1 Import a repository that is already a CUE module: commit a `tartan.cue` that imports nothing and leave `cue.mod/` unchanged, so the import doesn't fail (unit test evaluates the generated file in a v0.18 module beside a `package cuenv`)
- [x] 6.2 Keep imported issues project-less once projects exist; e2e imports into a fixture with projects and checks every issue is in the repository's Issues

## 7. Docs and verification

- [x] 7.1 Update the Nimbus docs in docs/: configuration (CUE v0.18, `projects` defaults, per-project `package tartan`), a new Projects page, Issues (moving), import (CUE modules, issues without a project), and deployment (listing `github.com/cuenv/cuenv` in `modules`)
- [ ] 7.2 Run scripts/e2e.sh and confirm it passes (the projects and kanban suites pass locally; CI runs the rest)

## Workflow follow-up

- Deploy, add `github.com/cuenv/cuenv@v0.86.0` to the forge's modules, then add the module deps and root `tartan.cue` to rawkode-academy and re-import its issues.
- Archive the change with `openspec archive monorepo-projects` once merged.
