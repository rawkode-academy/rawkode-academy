package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/infrastructure/deploys"
	achievements "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/games/secrets-of-kubernetes/achievements:cuenv"
	share_cards "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/games/secrets-of-kubernetes/share-cards:cuenv"
)

schema.#Project

name:        "rawkode-academy-games-deploy"
displayName: "Games deploy"

// Production game service deploys on Tartan. Lives outside
// projects/rawkode.academy/ because projects/rawkode.academy/env.cue binds
// 1Password references in `environment: production`, which Tartan jobs cannot
// read; Tartan deploy tasks read Infisical with their own token instead
// (deploys.#Worker).
//
// Pipelines:
//  - `share-cards` (`games-ski-share-cards-rpc`, stateless HTTP Worker with R2
//    `rawkode-academy-ugc` and no D1 migrations): active on pushes to `main`
//    and manual dispatch, replacing
//    rawkode-academy-game-sok-share-cards-{default,pullrequest}.yml.
//  - `achievements` (`games-ski-achievements-rpc`, HTTP Worker with remote D1
//    migrations against `games-ski-achievements` / `e2bf9ae1-d84e-4b01-b3dc-5213299b9c3c`):
//    manual-only trial until a supervised manual run passes and cutover retires
//    rawkode-academy-game-sok-achievements-default.yml.
//
// Each game service gets its own task and pipeline in this project so the
// remaining Secrets of Kubernetes services can join without changing existing
// pipeline names.
//
// Rollback:
//  1. From `projects/rawkode.academy/games/secrets-of-kubernetes/share-cards`
//     with CLOUDFLARE_ACCOUNT_ID and CLOUDFLARE_API_TOKEN set:
//       bun x wrangler rollback --name games-ski-share-cards-rpc
//     Or from `projects/rawkode.academy/games/secrets-of-kubernetes/achievements`:
//       bun x wrangler rollback --name games-ski-achievements-rpc
//     (Note: D1 schema migrations applied by `wrangler d1 migrations apply` are
//     forward-only and are not reverted by `wrangler rollback`.)
//  2. For `share-cards`, `git revert` the cutover commit (restoring
//     rawkode-academy-game-sok-share-cards-default.yml) and trigger a manual
//     GitHub deploy; for `achievements`, re-run
//     `rawkode-academy-game-sok-achievements-default.yml` while it remains
//     active prior to cutover.

let _t = tasks

// Deployed by Tartan: credentials come from Infisical, not 1Password.
_ownEnvironment:     true
_ownCloudflareToken: true

env: {
	CLOUDFLARE_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce"
	environment: production: deploys.#Worker
}

ci: pipelines: {
	"share-cards": {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t."share-cards"]
	}
	achievements: {
		providers:   ["tartan"]
		environment: "production"
		// Manual only for the trial: landing this change starts no deploy.
		when: manual: true
		tasks: [_t.achievements]
	}
}

tasks: [string]: hermetic: false

// Unify against share-cards's generated deploy task so any command or shape
// change in platform-service.cue or share-cards/service.cue fails `cue vet`.
let _shareCardsDeploy = share_cards.tasks.ciDeploy & {
	command: "sh"
	args:    ["-c", string]
}
let _shareCardsDeployCmd = _shareCardsDeploy.args[1]

let _shareCardsInputs = schema.#ModuleFiles & {
	paths: list.Concat([deploys.#WorkspaceFiles, [
		"cue.mod/**",
		"env.cue",
		"infrastructure/deploys/**",
		"projects/rawkode.academy/codegen/platform-service.cue",
		"projects/rawkode.academy/games/secrets-of-kubernetes/share-cards/**",
		"tools/games-deploy/env.cue",
	]])
}

tasks: "share-cards": schema.#Task & {
	description: "Deploy games-ski-share-cards-rpc to Cloudflare Workers"
	command:     "sh"
	args: [
		"-euc",
		"""
			root=$(git rev-parse --show-toplevel)
			cd "$root/projects/rawkode.academy/games/secrets-of-kubernetes/share-cards"
			exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
			""",
		"share-cards",
		_shareCardsDeployCmd,
	]
	env: {
		WRANGLER_SEND_METRICS:                 "false"
		WRANGLER_LOAD_DOT_ENV:                 "false"
		CLOUDFLARE_LOAD_DEV_VARS_FROM_DOT_ENV: "false"
		CLOUDFLARE_CF_FETCH_ENABLED:           "false"
	}
	inputs: [_shareCardsInputs]
}

// Unify against achievements's generated deploy task so any migration or deploy
// command change in platform-service.cue or achievements/service.cue fails `cue vet`.
let _achievementsDeploy = achievements.tasks.ciDeploy & {
	command: "sh"
	args:    ["-c", "bun x wrangler d1 migrations apply DB --remote --config ./data-model/wrangler.jsonc\nbun x cf deploy -m http --no-provision"]
}
let _achievementsDeployCmd = _achievementsDeploy.args[1]

// Every path or glob below matches tracked files only, avoiding gitignored
// cue.mod/gen/**, data-model/wrangler.jsonc, http/main.ts, and node_modules/**.
let _achievementsInputs = schema.#ModuleFiles & {
	paths: list.Concat([deploys.#WorkspaceFiles, [
		"cue.mod/module.cue",
		"env.cue",
		"infrastructure/deploys/deploys.cue",
		"projects/rawkode.academy/codegen/platform-service.cue",
		"projects/rawkode.academy/games/secrets-of-kubernetes/achievements/data-model/migrations/**",
		"projects/rawkode.academy/games/secrets-of-kubernetes/achievements/data-model/schema.ts",
		"projects/rawkode.academy/games/secrets-of-kubernetes/achievements/env.cue",
		"projects/rawkode.academy/games/secrets-of-kubernetes/achievements/http/http-service.ts",
		"projects/rawkode.academy/games/secrets-of-kubernetes/achievements/service.cue",
		"tools/games-deploy/env.cue",
	]])
}

tasks: achievements: schema.#Task & {
	description: "Apply D1 migrations and deploy games-ski-achievements-rpc to Cloudflare Workers"
	command:     "sh"
	args: [
		"-euc",
		"""
			root=$(git rev-parse --show-toplevel)
			cd "$root/projects/rawkode.academy/games/secrets-of-kubernetes/achievements"
			exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
			""",
		"achievements",
		_achievementsDeployCmd,
	]
	env: {
		WRANGLER_SEND_METRICS:                 "false"
		WRANGLER_LOAD_DOT_ENV:                 "false"
		CLOUDFLARE_LOAD_DEV_VARS_FROM_DOT_ENV: "false"
		CLOUDFLARE_CF_FETCH_ENABLED:           "false"
	}
	inputs: [_achievementsInputs]
}
