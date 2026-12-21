# Design

## Context

- Configuration is the root `package tartan` of a CUE module. `tartan-config::load` reads the root `*.cue` files, `cue.mod/`, and imported packages through a `ConfigSource` at one commit (500 files, 64 directories, 4 MiB). It writes them to a temporary directory and evaluates them with `cuengine::evaluate_module`. Dependencies resolve through `CUE_REGISTRY`, which points at the forge's own read-only registry and serves only the modules the deployment lists.
- cuengine 0.40.6 (the latest on crates.io) embeds CUE v0.16 and refuses `language: version: "v0.18.0"`. cuenv's `0.88.1` tag ships cuengine 0.88.1 (CUE v0.18 through the `rawkode/cue` fork) with the same `evaluate_module` API. It adds options this design uses: `recursive`, `export_paths`, `instance_failures`, `exclude_directories` and `unify`. It needs rustc 1.100.
- The repository actor owns an `installations` table keyed by `extension_id`. Each installation is its own extension actor and database (`installation_id`). Subscriptions and the outbox are per installation.
- Issues already has a nullable `project` column, a list filter and a badge. Nothing sets them except Issues' own `create` argument.
- In rawkode-academy, 79 `package cuenv` files exist and 76 of them are `#Project`s. Each project's `name` is a literal (`rawkode-chat`, `rawkode-academy-website`). The root `env.cue` is a `#Base`.

## Goals / Non-Goals

**Goals:**
- Discover projects with the same evaluation cuenv uses, so Tartan's idea of a project matches cuenv's.
- Give each project its own installations, without changing how repository installations behave.
- Let a monorepo configure all its projects from one file, and override per project.

**Non-Goals:**
- Running cuenv tasks or CI from the forge.
- Per-project access control. Projects inherit the repository's readers, participants and writers.
- A repository-wide view that combines issues from every project. That can be an Issues page later, once events from all project installations can be read in one place.
- Projects in repositories that don't use cuenv. A generic marker file can come later.

## Decisions

### Discovery evaluates `package cuenv` recursively with cuengine
Call `evaluate_module(root, "cuenv", {recursive: true, package_name: "cuenv", export_paths: ["name"], instance_failures: Skip})` over a checkout of the commit's `*.cue` files and `cue.mod/`. Each instance with a string `name` is a project. Instances that fail are reported per directory.

*Alternative:* parse `env.cue` statically and look for a top-level `name: "<literal>"`. That is cheaper and needs no registry, but it misses computed names and `#Project` embedded through another package, and it would disagree with cuenv. It stays available as a fallback if registry access proves fragile.

*Consequence:* evaluating needs `github.com/cuenv/cuenv` from the forge's registry. The deployment lists it like any other module (`sources: "github.com/cuenv": "registry.cue.works"`, `modules: ["github.com/cuenv/cuenv@v0.86.0"]`). Operators add each version that repositories pin, the same way they already handle Issues and Kanban versions.

### A separate, larger loader for discovery
Discovery walks the whole tree for `*.cue` (4,000 files / 2,000 directories / 32 MiB) rather than following imports from the root. It skips `node_modules`, `.git` and directories that hold no `.cue` file, and it runs only when the push touched a `*.cue` file or `cue.mod/`. The configuration loader keeps its current limits.

### Project identity is the cuenv name; the root path is an attribute
Installations, routes and events key projects by name. A directory move keeps the name, so it keeps the data. Renaming a project is a remove plus an add. The disabled installations stay, and putting the old name back restores them.

*Alternative:* key projects by root path, as Issues' `project` column does. Paths change more often than cuenv names (which are also used in cross-project task references), and paths are unwieldy in URLs.

### Project configuration is unified with root defaults through cuengine's `unify`
For each project root that holds a `package tartan` file, evaluate that directory as the target, with `unify` set to the root instance's `projects` field. Projects without their own package take `projects` from the root evaluation directly, with no extra evaluation. Because this is CUE unification, a project can add extensions and fill in defaults (`*"v0.10.0" | string`), but it can't contradict a concrete value. That keeps the "configured as code, one truth" rule.

*Alternative:* inherit installations at runtime (a project sees the repository's Issues). That gives no per-project database, which is the point.

### Installations table gains a `project` column
`installations(project TEXT NOT NULL DEFAULT '', extension_id, …)` with primary key `(project, extension_id)`. The empty string means the repository. A migration adds the column to existing rows. Reconciliation runs once per scope: the repository first, then the projects in name order. A failure in one project doesn't stop the others. The project graph is stored in a `projects(name PRIMARY KEY, root, commit)` table on the repository actor.

### Calls carry the project in their context
The kernel adds `project: {name, root}` to the call context it already passes (`ctx.extra`). Each project installation has its own database, so a project's Issues holds only that project's issues and needs no `project` argument; tools keep working unchanged in both scopes. The legacy `project` argument (a root path) stays for repository installations.

### Subscriptions are scoped by source
Event subscriptions match on extension id today. Project installations subscribe with their project as an extra source filter, so Kanban in rawkode-chat hears only rawkode-chat's Issues. Repository Git events (`push`, `ref.updated`) reach every scope.

### Moves are kernel-mediated export and import
Issues gains an `export` tool, which returns an issue with its comments in the import shape. The existing `import` tool learns to assign the next number when `number` is absent. The gateway runs export → import(target) → comment + close(source). If the import fails, the source is left untouched. If close fails after a successful import, the move is retried; the target is found again by a `movedFrom` marker, so the retry doesn't duplicate the issue.

### Import leaves issues project-less and never needs the module changed
Imported issues go to the repository's own Issues installation, with no project. Inferring a project from title scopes was considered and rejected: people file the issues themselves with the move action. When the source is already a CUE module, the import commits a `tartan.cue` holding the exported values of `issues.#Extension` and `types.#MultiSelect` (`id`, `version`, `settings`). It imports nothing, so `cue.mod/module.cue` keeps its dependencies and the cuenv tooling that reads it is unaffected. People can switch to importing the modules later to get CUE's checks.

### Web: project focused from two projects up
`/-/p/:project/` nests under the repository's `/-` routes, reusing `CodeView` (rooted at the project path), `ExtensionPage` and the tab slots. The switcher reads `GET …/projects`. With two or more projects, the sidebar tree lists the projects below the repository (`components/tree/`), by cuenv group, each expanding into its `repo.tab` contributions, rather than a project index page; the repository keeps its overview, and tabs come from the current project's installations. "Repository" is the switcher entry for the repository's own installations. With one project or none, the layout is unchanged.

*Alternative:* always show projects as a tab. That keeps a repository-centred view, which hides a monorepo's real units of work.

## Risks / Trade-offs

- [The registry must hold cuenv's module] → If the module is missing, discovery records `projects.refused` and keeps the previous graph. The docs and the deployment template list it, and the forge warns at startup when a repository's pinned cuenv version isn't listed.
- [Discovery cost on large monorepos (79 packages with the full cuenv schema)] → Run discovery only when CUE changed, use `export_paths: ["name"]` so only names are exported, and apply the size limits. Measure it on rawkode-academy during the e2e work.
- [Git dependency on cuenv instead of crates.io] → Pin it to a tag. The Docker build and CI already build cuengine's Go bridge with network access. Move back to crates.io when cuengine is published again.
- [Rust 1.100 toolchain bump] → Do it first, on its own, and run the full e2e before any project work.
- [Per-project numbering makes `#12` ambiguous across projects] → Links and mentions inside a project resolve within it. Cross-project references use `<project>#12`.
- [Imported GitHub numbers are kept per destination, so projects have sparse numbers] → This is expected. New issues take the next number above the highest.

## Migration Plan

1. Bump the toolchain to 1.100 and cuengine to 0.88.1, and let the import configure repositories that are already CUE modules. Ship this alone; existing repositories (language ≤ v0.16) keep evaluating. rawkode-academy can then be deleted and imported again, with its issues in the repository's Issues.
2. Add the installations `project` column migration (default `''`) and the `projects` table. Nothing changes for repositories without cuenv.
3. Add discovery, project configuration, routes and web. Deploy, then add `github.com/cuenv/cuenv` to the deployment's modules.
4. In rawkode-academy, add `projects` defaults that install Issues to `tartan.cue`. People then move issues into projects.

Rollback: steps 2–3 are additive. Turning discovery off leaves project installations disabled with their data kept.
