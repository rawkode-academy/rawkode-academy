---
status: proposed
date: 2026-12-16
decision-makers:
- rawkode
---

# Define every project in the monorepo with cuenv

## Context and Problem Statement

The monorepo holds about 75 projects in several languages: Astro and Bun sites, Rust services,
Cloudflare Workers, mobile apps, infrastructure and games. Each needs an environment, tasks, CI and,
increasingly, a place in Tartan's project view. Without one shared definition, every project
invents its own scripts, CI workflows drift apart, and tooling cannot tell where a project starts
or what it is called.

How should a project declare its environment, tasks, CI and identity?

## Decision Drivers

* One way to build, test and run any project, locally and in CI.
* CI that only runs what changed, without hand-maintained path filters.
* Secrets resolved at run time rather than committed or copied between systems.
* Metadata (name, display name, group) that other tools, including Tartan, can read without
  running code.
* Typed configuration that fails early when it is wrong.

## Considered Options

* cuenv: an `env.cue` per project, evaluated as CUE against `github.com/cuenv/cuenv/schema`
* Per-language tooling (package.json scripts, Cargo, Makefiles) plus hand-written GitHub Actions
* A monorepo build system such as Nx, Turborepo, Bazel or moon

## Decision Outcome

Chosen option: "cuenv", because it is the only option that covers environment, secrets, tasks and
generated CI in one typed file, across every language in the repository, and its CUE output can be
read by other tools without executing anything.

Every project has an `env.cue` that unifies with `schema.#Project`, sets `name` and, where useful,
`displayName` and `group`, and declares its tasks and CI pipelines. `cuenv sync -A` writes the
generated files (GitHub workflows, `wrangler.jsonc`, `package.json` and others), and the
`pull-request` workflow fails when they drift. The cuenv module version is pinned in
`cue.mod/module.cue`.

### Consequences

* Good, because any project builds and tests with `cuenv task <name>`, whatever its language.
* Good, because CI workflows are generated with path filters per project, so a change only runs
  the pipelines it affects.
* Good, because Tartan discovers projects, their display names and groups from the same files.
* Bad, because contributors must learn CUE and cuenv, and generated files must be re-synced after
  changes.
* Bad, because the monorepo depends on cuenv's release cadence; a schema bump touches every
  project and runs every pipeline.

### Confirmation

The `pull-request` workflow fails when generated files differ from `cuenv sync -A`. A new project
without an `env.cue` does not appear in CI or in Tartan's project list.

## Pros and Cons of the Options

### cuenv

* Good, because one typed file per project covers environment, secrets, tasks and CI.
* Good, because CUE is declarative, so other tools can evaluate it safely.
* Neutral, because it is young and evolves quickly.
* Bad, because the CUE learning curve is steeper than YAML or JSON.

### Per-language tooling plus hand-written workflows

* Good, because each ecosystem uses its familiar tools.
* Bad, because there is no shared task interface or project metadata, and workflows drift.

### Nx, Turborepo, Bazel or moon

* Good, because they offer task graphs and caching.
* Bad, because they are JavaScript-centred (Nx, Turborepo) or heavy to adopt across many languages
  (Bazel), and none manages environments, secrets and generated CI together.
