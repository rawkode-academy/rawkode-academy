package cuenv

import (
	"list"
	"strings"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/infrastructure/deploys"
	api "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/api:cuenv"
)

schema.#Project

name:        "rawkode-academy-api-deploy"
displayName: "API deploy"

// Production API gateway deploy on Tartan, trialling the replacement for
// GitHub Actions' rawkode-academy-api-default.yml. Lives outside
// projects/rawkode.academy/ because projects/rawkode.academy/env.cue binds
// 1Password references in `environment: production`, which Tartan jobs cannot
// read; Tartan deploy tasks read Infisical with their own token instead
// (deploys.#Worker).
//
// Runs api.tasks.collectSchemas, api.tasks.compose, and api.tasks.deploy (with
// the GitHub-only `nix shell nixpkgs#...` prefix stripped via CUE unification)
// so command drift fails `cue vet`.
//
// Manual only for the trial: no branch trigger and no schedule are enabled, so
// landing this project deploys nothing until a supervised manual run succeeds
// and cutover removes rawkode-academy-api-default.yml in the same change.
//
// Rollback:
//  1. From `projects/rawkode.academy/api` with CLOUDFLARE_ACCOUNT_ID and
//     CLOUDFLARE_API_TOKEN set:
//       bun x wrangler rollback --name platform-api-gateway
//  2. Or re-run `rawkode-academy-api-default.yml` while it remains active
//     prior to cutover.

let _t = tasks

// Deployed by Tartan: credentials come from Infisical, not 1Password.
_ownEnvironment:     true
_ownCloudflareToken: true

env: {
	CLOUDFLARE_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce"
	environment: production: deploys.#Worker
}

ci: pipelines: {
	deploy: {
		providers:   ["tartan"]
		environment: "production"
		// Manual only for the trial: landing this change starts no deploy.
		when: manual: true
		tasks: [_t.deploy]
	}
}

tasks: [string]: hermetic: false

// Unify against the API project's own build and deploy tasks so command or
// argument changes in projects/rawkode.academy/api/env.cue fail `cue vet`.
// On Tartan, `cuenv ci` already activates the root flake.nix devShell (bun,
// nodejs_24) and `flake:nixpkgs` is absent from runner flake registries.
let _collect = api.tasks.collectSchemas & {command: "bun", args: ["run", "scripts/collect-schemas.ts"]}
let _compose = api.tasks.compose & {command: "bun", args: ["run", "scripts/compose.ts"]}
let _apiDeployPrefix = "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c "
let _apiDeployRaw = api.tasks.deploy.args[1] & strings.HasPrefix(_apiDeployPrefix)
let _apiDeployCmd = strings.TrimPrefix(_apiDeployRaw, _apiDeployPrefix) & "bun x wrangler deploy"

// Every path or glob below matches tracked repository files only, avoiding
// gitignored cue.mod/gen/**, node_modules/**, schemas/**, and supergraph.graphql.
let _deployInputs = schema.#ModuleFiles & {
	paths: list.Concat([deploys.#WorkspaceFiles, [
		"cue.mod/module.cue",
		"env.cue",
		"infrastructure/deploys/deploys.cue",
		"packages/rich-text/package.json",
		"packages/rich-text/src/**",
		"projects/rawkode.academy/api/env.cue",
		"projects/rawkode.academy/api/package.json",
		"projects/rawkode.academy/api/scripts/collect-schemas.ts",
		"projects/rawkode.academy/api/scripts/compose.ts",
		"projects/rawkode.academy/api/src/**",
		"projects/rawkode.academy/api/tsconfig.json",
		"projects/rawkode.academy/api/worker-configuration.d.ts",
		"projects/rawkode.academy/api/wrangler.jsonc",
		"projects/rawkode.academy/codegen/platform-service.cue",
		"projects/rawkode.academy/platform/*/data-model/schema.ts",
		"projects/rawkode.academy/platform/*/read-model/**",
		"projects/rawkode.academy/platform/*/service.cue",
		"tools/api-deploy/env.cue",
	]])
}

tasks: deploy: schema.#Task & {
	description: "Collect subgraph schemas, compose the supergraph, and deploy platform-api-gateway"
	command:     "sh"
	args: [
		"-euc",
		"""
			root=$(git rev-parse --show-toplevel)
			cd "$root/projects/rawkode.academy/api"
			exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
			""",
		"api",
		"""
			\(_collect.command) \(strings.Join(_collect.args, " "))
			\(_compose.command) \(strings.Join(_compose.args, " "))
			test -s supergraph.graphql
			\(_apiDeployCmd)
			""",
	]
	env: {
		// Install the federated platform services alongside projects/rawkode.academy/api
		// so scripts/collect-schemas.ts can run each read-model/publish.ts on a fresh checkout.
		ALSO_INSTALL:                          "projects/rawkode.academy/platform/*"
		WRANGLER_SEND_METRICS:                 "false"
		WRANGLER_LOAD_DOT_ENV:                 "false"
		CLOUDFLARE_LOAD_DEV_VARS_FROM_DOT_ENV: "false"
		CLOUDFLARE_CF_FETCH_ENABLED:           "false"
	}
	inputs: [_deployInputs]
}
