package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/infrastructure/deploys"
	achievements "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/games/secrets-of-kubernetes/achievements:cuenv"
	share_cards "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/games/secrets-of-kubernetes/share-cards:cuenv"
	svc_leaderboard "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/games/secrets-of-kubernetes/leaderboard:cuenv"
	svc_player_learned_phrases "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/games/secrets-of-kubernetes/player-learned-phrases:cuenv"
	svc_player_stats "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/games/secrets-of-kubernetes/player-stats:cuenv"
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
//    active on pushes to `main` and manual dispatch, replacing
//    rawkode-academy-game-sok-achievements-{default,pullrequest}.yml.
//  - Manual-only trials (`when: manual: true`, GitHub Actions workflows still
//    active until supervised manual runs pass and cutover retires them):
//    - `leaderboard` (`games-ski-leaderboard-rpc`, D1 `games-ski-leaderboard` /
//      `757791da-d31e-476a-a6ab-669ed19d38eb`)
//    - `player-learned-phrases` (`games-ski-player-learned-phrases-rpc`, D1
//      `games-ski-player-learned-phrases` / `19c4aaee-cf4b-4d42-8e4b-41219b780590`,
//      imports `constants/insults.ts`)
//    - `player-stats` (`games-ski-player-stats-rpc`, D1 `games-ski-player-stats` /
//      `accba40f-4eae-4cbc-866d-8e28062edafe`)
//
// Each game service gets its own task and pipeline in this project so all
// Secrets of Kubernetes services share one deploy project without changing
// existing pipeline names.
//
// Rollback:
//  1. From the game's directory under
//     `projects/rawkode.academy/games/secrets-of-kubernetes/<service>` with
//     CLOUDFLARE_ACCOUNT_ID and CLOUDFLARE_API_TOKEN set:
//       bun x wrangler rollback --name games-ski-<service>-rpc
//     (Note: D1 schema migrations applied by `wrangler d1 migrations apply` are
//     forward-only and are not reverted by `wrangler rollback`.)
//  2. For `share-cards` and `achievements`, `git revert` the cutover commit
//     (restoring `rawkode-academy-game-sok-{share-cards,achievements}-default.yml`)
//     and trigger a manual GitHub deploy. For `leaderboard`,
//     `player-learned-phrases`, and `player-stats`, re-run their active GitHub
//     Actions `*-default.yml` workflows while they remain active prior to
//     cutover.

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
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t.achievements]
	}
	for name, _ in _trialGames {
		(name): {
			providers:   ["tartan"]
			environment: "production"
			// Manual only for the trial: landing this change starts no deploy.
			when: manual: true
			tasks: [_t[name]]
		}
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

let _d1HttpDeployCmd = "bun x wrangler d1 migrations apply DB --remote --config ./data-model/wrangler.jsonc\nbun x cf deploy -m http --no-provision"

// Unify against achievements's generated deploy task so any migration or deploy
// command change in platform-service.cue or achievements/service.cue fails `cue vet`.
let _achievementsDeploy = achievements.tasks.ciDeploy & {
	command: "sh"
	args:    ["-c", _d1HttpDeployCmd]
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

let _trialGames = {
	leaderboard: {
		service:    svc_leaderboard
		dir:        "projects/rawkode.academy/games/secrets-of-kubernetes/leaderboard"
		worker:     "games-ski-leaderboard-rpc"
		extraPaths: []
	}
	"player-learned-phrases": {
		service: svc_player_learned_phrases
		dir:     "projects/rawkode.academy/games/secrets-of-kubernetes/player-learned-phrases"
		worker:  "games-ski-player-learned-phrases-rpc"
		extraPaths: [
			"projects/rawkode.academy/games/secrets-of-kubernetes/constants/insults.ts",
			"projects/rawkode.academy/games/secrets-of-kubernetes/constants/types.ts",
		]
	}
	"player-stats": {
		service:    svc_player_stats
		dir:        "projects/rawkode.academy/games/secrets-of-kubernetes/player-stats"
		worker:     "games-ski-player-stats-rpc"
		extraPaths: []
	}
}

for name, cfg in _trialGames {
	let _deploy = cfg.service.tasks.ciDeploy & {
		command: "sh"
		args:    ["-c", _d1HttpDeployCmd]
	}
	tasks: (name): schema.#Task & {
		description: "Apply D1 migrations and deploy \(cfg.worker) to Cloudflare Workers"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/\(cfg.dir)"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
				""",
			name,
			_deploy.args[1],
		]
		env: {
			WRANGLER_SEND_METRICS:                 "false"
			WRANGLER_LOAD_DOT_ENV:                 "false"
			CLOUDFLARE_LOAD_DEV_VARS_FROM_DOT_ENV: "false"
			CLOUDFLARE_CF_FETCH_ENABLED:           "false"
		}
		inputs: [schema.#ModuleFiles & {
			paths: list.Concat([deploys.#WorkspaceFiles, [
				"cue.mod/module.cue",
				"env.cue",
				"infrastructure/deploys/deploys.cue",
				"projects/rawkode.academy/codegen/platform-service.cue",
				"\(cfg.dir)/data-model/migrations/**",
				"\(cfg.dir)/data-model/schema.ts",
				"\(cfg.dir)/env.cue",
				"\(cfg.dir)/http/http-service.ts",
				"\(cfg.dir)/service.cue",
				"tools/games-deploy/env.cue",
			], cfg.extraPaths])
		}]
	}
}
