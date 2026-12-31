package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/infrastructure/deploys"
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
// Starts with `share-cards` (`games-ski-share-cards-rpc`, stateless HTTP Worker
// with R2 `rawkode-academy-ugc` and no D1 migrations) as a manual-only trial.
// No branch trigger and no schedule are enabled here, so landing this project
// deploys nothing until a supervised manual run passes and cutover retires
// rawkode-academy-game-sok-share-cards-default.yml in the same change.
//
// Each game service gets its own task and pipeline in this project so the
// remaining Secrets of Kubernetes services can join without changing existing
// pipeline names.
//
// Rollback:
//  1. From `projects/rawkode.academy/games/secrets-of-kubernetes/share-cards`
//     with CLOUDFLARE_ACCOUNT_ID and CLOUDFLARE_API_TOKEN set:
//       bun x wrangler rollback --name games-ski-share-cards-rpc
//  2. Or re-run `rawkode-academy-game-sok-share-cards-default.yml` while it
//     remains active prior to cutover.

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
		// Manual only for the trial: landing this change starts no deploy.
		when: manual: true
		tasks: [_t."share-cards"]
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
