package cuenv

import (
	"list"
	"strings"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/infrastructure/deploys"
	klustered_dev "github.com/rawkode-academy/rawkode-academy/projects/klustered.dev:cuenv"
	identity "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/identity:cuenv"
	rawkode_link "github.com/rawkode-academy/rawkode-academy/projects/rawkode.link:cuenv"
	rawkode_studio "github.com/rawkode-academy/rawkode-academy/projects/rawkode.studio:cuenv"
)

schema.#Project

name:        "rawkode-academy-sites-deploy"
displayName: "Sites deploy"

// Manual-only production deploy trials on Tartan for standalone Worker and
// Astro-on-Workers sites (`rawkode-link`, `klustered-dev`, `rawkode-studio`,
// and `identity`). Lives outside projects/rawkode.academy/ because
// projects/rawkode.academy/env.cue binds 1Password references in
// `environment: production`, which Tartan jobs cannot read; Tartan deploy
// tasks read Infisical with their own token instead (deploys.#Worker).
//
// No branch trigger and no schedule are enabled here, so landing this project
// deploys nothing until a supervised manual run passes for each service and a
// later cutover PR retires its GitHub Actions `*-default.yml` workflow.
//
// Services:
//  - `rawkode-link`: projects/rawkode.link (`bun x cf deploy --no-provision`).
//  - `klustered-dev`: projects/klustered.dev (strips the GitHub `nix shell`
//    wrapper from `build` and `deploy.main`).
//  - `rawkode-studio`: projects/rawkode.studio (strips the GitHub `nix shell`
//    wrapper across `check`, `test`, `build`, `deploy:dry-run`, `migrate`, and
//    `deploy`, installing the workspace `notifications` package via
//    ALSO_INSTALL).
//  - `identity`: projects/rawkode.academy/identity (runs the `build`,
//    `migrations.remote`, and `deploy` args with `bun` directly instead of the
//    local NixOS `identity-bun` wrapper, because Tartan already activates the
//    root flake.nix devShell with bun and nodejs_24).
//
// Rollback:
//  - Re-run the service's GitHub Actions `*-default.yml` workflow while it
//    remains active prior to cutover, or roll back the Worker with
//    `bun x wrangler rollback` from the project directory with
//    CLOUDFLARE_ACCOUNT_ID and CLOUDFLARE_API_TOKEN set.
//  - D1 migrations in `rawkode-studio` (`rawkode-academy-studio`) and
//    `identity` (`identity`) are forward-only; rolling back Worker code does
//    not revert applied schema or data migrations.

let _t = tasks

// Deployed by Tartan: credentials come from Infisical, not 1Password.
_ownEnvironment:     true
_ownCloudflareToken: true

env: {
	CLOUDFLARE_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce"
	environment: production: deploys.#Worker
}

ci: pipelines: {
	"rawkode-link": {
		providers:   ["tartan"]
		environment: "production"
		// Manual only for the trial: landing this change starts no deploy.
		when: manual: true
		tasks: [_t."rawkode-link"]
	}
	"klustered-dev": {
		providers:   ["tartan"]
		environment: "production"
		// Manual only for the trial: landing this change starts no deploy.
		when: manual: true
		tasks: [_t."klustered-dev"]
	}
	"rawkode-studio": {
		providers:   ["tartan"]
		environment: "production"
		// Manual only for the trial: landing this change starts no deploy.
		when: manual: true
		tasks: [_t."rawkode-studio"]
	}
	identity: {
		providers:   ["tartan"]
		environment: "production"
		// Manual only for the trial: landing this change starts no deploy.
		when: manual: true
		tasks: [_t.identity]
	}
}

tasks: [string]: hermetic: false

let _nixPrefix = "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c "

let _commonInputs = list.Concat([deploys.#WorkspaceFiles, [
	"cue.mod/module.cue",
	"env.cue",
	"infrastructure/deploys/deploys.cue",
	"tools/sites-deploy/env.cue",
]])

let _workerEnv = {
	WRANGLER_SEND_METRICS:                 "false"
	WRANGLER_LOAD_DOT_ENV:                 "false"
	CLOUDFLARE_LOAD_DEV_VARS_FROM_DOT_ENV: "false"
	CLOUDFLARE_CF_FETCH_ENABLED:           "false"
}

let _astroWorkerEnv = _workerEnv & {
	ASTRO_TELEMETRY_DISABLED: "1"
	NODE_OPTIONS:             "--dns-result-order=ipv4first"
}

// Unify against each project's own deploy task definitions so command or
// wrapper changes in those env.cue files fail `cue vet`.
let _rawkodeLinkDeploy = rawkode_link.tasks.deploy & {
	command: "bun"
	args:    ["x", "cf", "deploy", "--no-provision"]
}
let _rawkodeLinkDeployCmd = strings.Join(list.Concat([[_rawkodeLinkDeploy.command], _rawkodeLinkDeploy.args]), " ")

let _klusteredBuild = klustered_dev.tasks.build & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _klusteredDeploy = klustered_dev.tasks.deploy.main & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _klusteredCmd = strings.Join([
	strings.TrimPrefix(_klusteredBuild.args[1], _nixPrefix) & !~"nix shell",
	strings.TrimPrefix(_klusteredDeploy.args[1], _nixPrefix) & !~"nix shell",
], " && ")

let _studioCheck = rawkode_studio.tasks.check & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _studioTest = rawkode_studio.tasks.test & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _studioBuild = rawkode_studio.tasks.build & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _studioDryRun = rawkode_studio.tasks.deploy."dry-run" & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _studioMigrate = rawkode_studio.tasks.migrations.remote & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _studioDeploy = rawkode_studio.tasks.deploy.main & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _studioCmd = strings.Join([
	strings.TrimPrefix(_studioCheck.args[1], _nixPrefix) & !~"nix shell",
	strings.TrimPrefix(_studioTest.args[1], _nixPrefix) & !~"nix shell",
	strings.TrimPrefix(_studioBuild.args[1], _nixPrefix) & !~"nix shell",
	strings.TrimPrefix(_studioDryRun.args[1], _nixPrefix) & !~"nix shell",
	strings.TrimPrefix(_studioMigrate.args[1], _nixPrefix) & !~"nix shell",
	strings.TrimPrefix(_studioDeploy.args[1], _nixPrefix) & !~"nix shell",
], " && ")

// `identity/env.cue` invokes `identity-bun`, a local NixOS flake wrapper; on
// Tartan the root flake.nix devShell already provides bun and nodejs_24.
let _identityBuild = identity.tasks.build & {
	command: "identity-bun"
	args:    ["run", "build"]
}
let _identityMigrate = identity.tasks.migrations.remote & {
	command: "identity-bun"
	args:    ["x", "wrangler", "d1", "migrations", "apply", "identity", "--remote"]
}
let _identityDeploy = identity.tasks.deploy & {
	command: "identity-bun"
	args:    ["x", "wrangler", "deploy"]
}
let _identityCmd = strings.Join([
	strings.Join(list.Concat([["bun"], _identityBuild.args]), " "),
	strings.Join(list.Concat([["bun"], _identityMigrate.args]), " "),
	strings.Join(list.Concat([["bun"], _identityDeploy.args]), " "),
], " && ")

let _rawkodeLinkInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.link/cloudflare.config.ts",
		"projects/rawkode.link/env.cue",
		"projects/rawkode.link/package.json",
		"projects/rawkode.link/src/**",
		"projects/rawkode.link/tsconfig.json",
	]])
}

let _klusteredInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/klustered.dev/astro.config.mjs",
		"projects/klustered.dev/env.cue",
		"projects/klustered.dev/package.json",
		"projects/klustered.dev/public/**",
		"projects/klustered.dev/src/**",
		"projects/klustered.dev/tsconfig.json",
		"projects/klustered.dev/uno.config.ts",
		"projects/klustered.dev/wrangler.jsonc",
	]])
}

let _studioInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/platform/notifications/package.json",
		"projects/rawkode.academy/platform/notifications/src/**",
		"projects/rawkode.studio/astro.config.mts",
		"projects/rawkode.studio/data-model/**",
		"projects/rawkode.studio/env.cue",
		"projects/rawkode.studio/package.json",
		"projects/rawkode.studio/scripts/**",
		"projects/rawkode.studio/src/**",
		"projects/rawkode.studio/tsconfig.json",
		"projects/rawkode.studio/vite.config.ts",
		"projects/rawkode.studio/wrangler.jsonc",
	]])
}

let _identityInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/identity/astro.config.mjs",
		"projects/rawkode.academy/identity/drizzle.config.ts",
		"projects/rawkode.academy/identity/env.cue",
		"projects/rawkode.academy/identity/migrations/**",
		"projects/rawkode.academy/identity/package.json",
		"projects/rawkode.academy/identity/public/**",
		"projects/rawkode.academy/identity/src/**",
		"projects/rawkode.academy/identity/tsconfig.json",
		"projects/rawkode.academy/identity/worker-configuration.d.ts",
		"projects/rawkode.academy/identity/wrangler.jsonc",
	]])
}

tasks: {
	"rawkode-link": schema.#Task & {
		description: "Deploy rawkode.link to Cloudflare Workers"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.link"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
				""",
			"rawkode-link",
			_rawkodeLinkDeployCmd,
		]
		env:    _workerEnv
		inputs: [_rawkodeLinkInputs]
	}

	"klustered-dev": schema.#Task & {
		description: "Build and deploy klustered.dev to Cloudflare Workers"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/klustered.dev"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
				""",
			"klustered-dev",
			_klusteredCmd,
		]
		env:    _astroWorkerEnv
		inputs: [_klusteredInputs]
	}

	"rawkode-studio": schema.#Task & {
		description: "Check, test, build, migrate, and deploy rawkode.studio to Cloudflare Workers"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.studio"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
				""",
			"rawkode-studio",
			_studioCmd,
		]
		env: _astroWorkerEnv & {
			ALSO_INSTALL: "projects/rawkode.academy/platform/notifications"
		}
		inputs: [_studioInputs]
	}

	identity: schema.#Task & {
		description: "Build, migrate, and deploy rawkode.academy identity to Cloudflare Workers"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.academy/identity"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
				""",
			"identity",
			_identityCmd,
		]
		env:    _astroWorkerEnv
		inputs: [_identityInputs]
	}
}
