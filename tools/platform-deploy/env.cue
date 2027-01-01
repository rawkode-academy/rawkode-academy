package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/infrastructure/deploys"
	content "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/content:cuenv"
	brackets "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/brackets:cuenv"
	video_collaborations "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/video-collaborations:cuenv"
	svc_achievements "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/achievements:cuenv"
	svc_adrs "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/adrs:cuenv"
	svc_casting_credits "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/casting-credits:cuenv"
	svc_changelog "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/changelog:cuenv"
	svc_chapters "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/chapters:cuenv"
	svc_collaboration_reviews "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/collaboration-reviews:cuenv"
	svc_courses "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/courses:cuenv"
	svc_email_preferences "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/email-preferences:cuenv"
	svc_emoji_reactions "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/emoji-reactions:cuenv"
	svc_episodes "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/episodes:cuenv"
	svc_leaderboard "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/leaderboard:cuenv"
	svc_news "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/news:cuenv"
	svc_people "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/people:cuenv"
	svc_watch_history "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/watch-history:cuenv"
)

schema.#Project

name:        "rawkode-academy-platform-deploy"
displayName: "Platform deploy"

// Manual-only production deploy trials on Tartan for #PlatformService Workers
// (`content`, `brackets`, `video-collaborations`, plus Batch 1: `achievements`,
// `adrs`, `casting-credits`, `changelog`, `chapters`, `collaboration-reviews`,
// `courses`, `email-preferences`, `emoji-reactions`, `episodes`, `leaderboard`,
// `news`, `people`, and `watch-history`).
// Lives outside projects/rawkode.academy/ because projects/rawkode.academy/env.cue
// binds 1Password references in `environment: production`, which Tartan jobs
// cannot read; Tartan deploy tasks read Infisical with their own token instead
// (deploys.#Worker).
//
// No branch trigger and no schedule are enabled here, so landing this project
// deploys nothing until supervised manual runs pass and cutover PRs retire the
// corresponding GitHub Actions `*-default.yml` and `*-pullrequest.yml`
// workflows.
//
// Initial special-binding services:
//  - `content`: projects/rawkode.academy/content (`platform-content-rpc`, R2
//    `rawkode-academy-content`, custom domain `content.rawkode.academy`, no D1
//    migrations).
//  - `brackets`: projects/rawkode.academy/platform/brackets
//    (`platform-brackets-read-model` and `platform-brackets-write-model`, D1
//    `platform-brackets` / `d8241042-0b2b-4d7a-881f-eff9df812c62`, Cloudflare
//    Workflows `generate-bracket` and `record-result`).
//  - `video-collaborations`: projects/rawkode.academy/platform/video-collaborations
//    (`platform-video-collaborations-read-model`, D1
//    `platform-video-collaborations` / `4f2f882e-1a7f-4873-b5d6-9fc85f9efd4d`,
//    KV `ANALYTICS_SNAPSHOT` / `28d816db99f34b06b48db5fec83bc06d`, imports
//    `packages/guest-scope/partner.ts`).
//
// Batch 1 services (all under projects/rawkode.academy/platform/):
//  - Remaining Cloudflare Workflows: `emoji-reactions` (`react-to-content`),
//    `watch-history` (`update-watch-position`).
//  - First 12 alphabetical remaining: `achievements`, `adrs`,
//    `casting-credits`, `changelog`, `chapters`, `collaboration-reviews`,
//    `courses`, `email-preferences`, `episodes`, `leaderboard`, `news`,
//    `people`.
//  - `adrs`, `changelog`, `courses`, and `news` import
//    `@rawkodeacademy/rich-text` (`workspace:*`) and pass
//    `ALSO_INSTALL: "packages/rich-text"`.
//
// Rollback:
//  - Re-run each service's active GitHub Actions `*-default.yml` workflow while
//    it remains active prior to cutover, or roll back the Worker with
//    `bun x wrangler rollback --name <worker>` from the service directory with
//    CLOUDFLARE_ACCOUNT_ID and CLOUDFLARE_API_TOKEN set.
//  - D1 migrations applied by `wrangler d1 migrations apply` for all
//    D1-backed services (`brackets`, `video-collaborations`, and every Batch 1
//    service) are forward-only; rolling back Worker code does not revert
//    applied schema or data migrations.

let _t = tasks

// Deployed by Tartan: credentials come from Infisical, not 1Password.
_ownEnvironment:     true
_ownCloudflareToken: true

env: {
	CLOUDFLARE_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce"
	environment: production: deploys.#Worker
}

ci: pipelines: {
	content: {
		providers:   ["tartan"]
		environment: "production"
		// Manual only for the trial: landing this change starts no deploy.
		when: manual: true
		tasks: [_t.content]
	}
	brackets: {
		providers:   ["tartan"]
		environment: "production"
		// Manual only for the trial: landing this change starts no deploy.
		when: manual: true
		tasks: [_t.brackets]
	}
	"video-collaborations": {
		providers:   ["tartan"]
		environment: "production"
		// Manual only for the trial: landing this change starts no deploy.
		when: manual: true
		tasks: [_t."video-collaborations"]
	}
	for name, _ in _batch1 {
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

let _workerEnv = {
	WRANGLER_SEND_METRICS:                 "false"
	WRANGLER_LOAD_DOT_ENV:                 "false"
	CLOUDFLARE_LOAD_DEV_VARS_FROM_DOT_ENV: "false"
	CLOUDFLARE_CF_FETCH_ENABLED:           "false"
}

let _commonInputs = list.Concat([deploys.#WorkspaceFiles, [
	"cue.mod/module.cue",
	"env.cue",
	"infrastructure/deploys/deploys.cue",
	"projects/rawkode.academy/codegen/platform-service.cue",
	"tools/platform-deploy/env.cue",
]])

// Unify directly against each service's generated `tasks.ciDeploy` so any
// migration or deploy command change in platform-service.cue or service.cue
// fails `cue vet`.
let _contentDeploy = content.tasks.ciDeploy & {
	command: "sh"
	args:    ["-c", "bun x cf deploy -m http --no-provision"]
}
let _contentDeployCmd = _contentDeploy.args[1]

let _bracketsDeploy = brackets.tasks.ciDeploy & {
	command: "sh"
	args:    ["-c", "bun x wrangler d1 migrations apply DB --remote --config ./data-model/wrangler.jsonc\nbun x cf deploy -m read-model --no-provision\nbun x cf deploy -m write-model --no-provision"]
}
let _bracketsDeployCmd = _bracketsDeploy.args[1]

let _videoCollaborationsDeploy = video_collaborations.tasks.ciDeploy & {
	command: "sh"
	args:    ["-c", "bun x wrangler d1 migrations apply DB --remote --config ./data-model/wrangler.jsonc\nbun x cf deploy -m read-model --no-provision"]
}
let _videoCollaborationsDeployCmd = _videoCollaborationsDeploy.args[1]

// Every path or glob below matches tracked files only, avoiding gitignored
// codegen outputs (package.json, cloudflare.config.ts, data-model/wrangler.jsonc,
// http/main.ts, read-model/main.ts, read-model/publish.ts, read-model/schema.gql,
// write-model/wrangler.jsonc).
let _contentInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/content/env.cue",
		"projects/rawkode.academy/content/http/cache-policy.ts",
		"projects/rawkode.academy/content/http/content-handler.ts",
		"projects/rawkode.academy/content/http/http-service.ts",
		"projects/rawkode.academy/content/http/public-key-policy.ts",
		"projects/rawkode.academy/content/http/worker-configuration.d.ts",
		"projects/rawkode.academy/content/service.cue",
	]])
}

let _bracketsInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/platform/brackets/data-model/client.ts",
		"projects/rawkode.academy/platform/brackets/data-model/integrations/**",
		"projects/rawkode.academy/platform/brackets/data-model/migrations/**",
		"projects/rawkode.academy/platform/brackets/data-model/schema.ts",
		"projects/rawkode.academy/platform/brackets/env.cue",
		"projects/rawkode.academy/platform/brackets/read-model/schema.ts",
		"projects/rawkode.academy/platform/brackets/service.cue",
		"projects/rawkode.academy/platform/brackets/write-model/*.ts",
	]])
}

// `read-model/schema.ts` imports `packages/guest-scope/partner.ts` directly
// (zero imports or package.json, so ALSO_INSTALL is not needed).
let _videoCollaborationsInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"packages/guest-scope/partner.ts",
		"projects/rawkode.academy/platform/video-collaborations/data-model/client.ts",
		"projects/rawkode.academy/platform/video-collaborations/data-model/migrations/**",
		"projects/rawkode.academy/platform/video-collaborations/data-model/schema.ts",
		"projects/rawkode.academy/platform/video-collaborations/env.cue",
		"projects/rawkode.academy/platform/video-collaborations/read-model/schema.ts",
		"projects/rawkode.academy/platform/video-collaborations/service.cue",
	]])
}

tasks: {
	content: schema.#Task & {
		description: "Deploy platform-content-rpc to Cloudflare Workers"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.academy/content"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
				""",
			"content",
			_contentDeployCmd,
		]
		env:    _workerEnv
		inputs: [_contentInputs]
	}

	brackets: schema.#Task & {
		description: "Apply D1 migrations and deploy platform-brackets read-model and write-model to Cloudflare Workers"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.academy/platform/brackets"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
				""",
			"brackets",
			_bracketsDeployCmd,
		]
		env:    _workerEnv
		inputs: [_bracketsInputs]
	}

	"video-collaborations": schema.#Task & {
		description: "Apply D1 migrations and deploy platform-video-collaborations-read-model to Cloudflare Workers"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.academy/platform/video-collaborations"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
				""",
			"video-collaborations",
			_videoCollaborationsDeployCmd,
		]
		env:    _workerEnv
		inputs: [_videoCollaborationsInputs]
	}

	for name, svc in _batch1 {
		(name): schema.#Task & {
			description: svc.description
			command:     "sh"
			args: [
				"-euc",
				"""
					root=$(git rev-parse --show-toplevel)
					cd "$root/projects/rawkode.academy/platform/\(name)"
					exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
					""",
				name,
				svc.deploy.args[1],
			]
			env: svc.env
			inputs: [schema.#ModuleFiles & {
				paths: list.Concat([
					_commonInputs,
					svc.extraInputs,
					[for file in svc.files {"projects/rawkode.academy/platform/\(name)/\(file)"}],
				])
			}]
		}
	}
}

let _d1ReadCmd = "bun x wrangler d1 migrations apply DB --remote --config ./data-model/wrangler.jsonc\nbun x cf deploy -m read-model --no-provision"
let _d1ReadWriteCmd = _d1ReadCmd + "\nbun x cf deploy -m write-model --no-provision"
let _d1ReadHttpCmd = _d1ReadCmd + "\nbun x cf deploy -m http --no-provision"

let _richTextWorkerEnv = _workerEnv & {
	ALSO_INSTALL: "packages/rich-text"
}

let _richTextInputs = [
	"packages/rich-text/package.json",
	"packages/rich-text/src/**",
]

// Batch 1 #PlatformService trials. Each entry unifies directly against its
// generated `tasks.ciDeploy` so any command change fails `cue vet`. Every path
// or glob lists tracked files only, avoiding gitignored codegen outputs.
let _batch1 = {
	achievements: {
		description: "Apply D1 migrations and deploy platform-achievements read-model and write-model to Cloudflare Workers"
		deploy:      svc_achievements.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadWriteCmd]}
		env:         _workerEnv
		extraInputs: []
		files: [
			"data-model/migrations/**",
			"data-model/schema.ts",
			"env.cue",
			"read-model/schema.ts",
			"service.cue",
			"write-model/main.ts",
		]
	}
	adrs: {
		description: "Apply D1 migrations and deploy platform-adrs-read-model to Cloudflare Workers"
		deploy:      svc_adrs.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}
		env:         _richTextWorkerEnv
		extraInputs: _richTextInputs
		files: [
			"data-model/client.ts",
			"data-model/migrations/**",
			"data-model/schema.ts",
			"env.cue",
			"read-model/batch.ts",
			"read-model/schema.ts",
			"service.cue",
		]
	}
	"casting-credits": {
		description: "Apply D1 migrations and deploy platform-casting-credits-read-model to Cloudflare Workers"
		deploy:      svc_casting_credits.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}
		env:         _workerEnv
		extraInputs: []
		files: [
			"data-model/client.ts",
			"data-model/migrations/**",
			"data-model/schema.ts",
			"env.cue",
			"read-model/schema.ts",
			"service.cue",
		]
	}
	changelog: {
		description: "Apply D1 migrations and deploy platform-changelog-read-model to Cloudflare Workers"
		deploy:      svc_changelog.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}
		env:         _richTextWorkerEnv
		extraInputs: _richTextInputs
		files: [
			"data-model/client.ts",
			"data-model/migrations/**",
			"data-model/schema.ts",
			"env.cue",
			"read-model/schema.ts",
			"service.cue",
		]
	}
	chapters: {
		description: "Apply D1 migrations and deploy platform-chapters-read-model to Cloudflare Workers"
		deploy:      svc_chapters.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}
		env:         _workerEnv
		extraInputs: []
		files: [
			"data-model/client.ts",
			"data-model/migrations/**",
			"data-model/schema.ts",
			"env.cue",
			"read-model/schema.ts",
			"service.cue",
		]
	}
	"collaboration-reviews": {
		description: "Apply D1 migrations and deploy platform-collaboration-reviews-read-model to Cloudflare Workers"
		deploy:      svc_collaboration_reviews.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}
		env:         _workerEnv
		extraInputs: []
		files: [
			"data-model/client.ts",
			"data-model/migrations/**",
			"data-model/schema.ts",
			"env.cue",
			"read-model/policy.ts",
			"read-model/schema.ts",
			"service.cue",
		]
	}
	courses: {
		description: "Apply D1 migrations and deploy platform-courses-read-model to Cloudflare Workers"
		deploy:      svc_courses.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}
		env:         _richTextWorkerEnv
		extraInputs: _richTextInputs
		files: [
			"data-model/client.ts",
			"data-model/migrations/**",
			"data-model/schema.ts",
			"env.cue",
			"read-model/batch.ts",
			"read-model/schema.ts",
			"service.cue",
		]
	}
	"email-preferences": {
		description: "Apply D1 migrations and deploy platform-email-preferences read-model and http workers to Cloudflare Workers"
		deploy:      svc_email_preferences.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadHttpCmd]}
		env:         _workerEnv
		extraInputs: []
		files: [
			"data-model/migrations/**",
			"data-model/schema.ts",
			"env.cue",
			"http/http-service.ts",
			"read-model/schema.ts",
			"service.cue",
		]
	}
	"emoji-reactions": {
		description: "Apply D1 migrations and deploy platform-emoji-reactions read-model and write-model to Cloudflare Workers"
		deploy:      svc_emoji_reactions.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadWriteCmd]}
		env:         _workerEnv
		extraInputs: []
		files: [
			"data-model/integrations/**",
			"data-model/migrations/**",
			"data-model/personId-resolver.ts",
			"data-model/schema.ts",
			"env.cue",
			"read-model/schema.ts",
			"service.cue",
			"write-model/*.ts",
		]
	}
	episodes: {
		description: "Apply D1 migrations and deploy platform-episodes-read-model to Cloudflare Workers"
		deploy:      svc_episodes.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}
		env:         _workerEnv
		extraInputs: []
		files: [
			"data-model/client.ts",
			"data-model/migrations/**",
			"data-model/schema.ts",
			"env.cue",
			"read-model/schema.ts",
			"service.cue",
		]
	}
	leaderboard: {
		description: "Apply D1 migrations and deploy platform-leaderboard read-model and write-model to Cloudflare Workers"
		deploy:      svc_leaderboard.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadWriteCmd]}
		env:         _workerEnv
		extraInputs: []
		files: [
			"data-model/migrations/**",
			"data-model/schema.ts",
			"env.cue",
			"read-model/schema.ts",
			"service.cue",
			"write-model/main.ts",
		]
	}
	news: {
		description: "Apply D1 migrations and deploy platform-news-read-model to Cloudflare Workers"
		deploy:      svc_news.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}
		env:         _richTextWorkerEnv
		extraInputs: _richTextInputs
		files: [
			"data-model/client.ts",
			"data-model/migrations/**",
			"data-model/schema.ts",
			"env.cue",
			"read-model/batch.ts",
			"read-model/schema.ts",
			"service.cue",
		]
	}
	people: {
		description: "Apply D1 migrations and deploy platform-people-read-model to Cloudflare Workers"
		deploy:      svc_people.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}
		env:         _workerEnv
		extraInputs: []
		files: [
			"data-model/client.ts",
			"data-model/migrations/**",
			"data-model/schema.ts",
			"env.cue",
			"read-model/schema.ts",
			"service.cue",
		]
	}
	"watch-history": {
		description: "Apply D1 migrations and deploy platform-watch-history read-model and write-model to Cloudflare Workers"
		deploy:      svc_watch_history.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadWriteCmd]}
		env:         _workerEnv
		extraInputs: []
		files: [
			"data-model/migrations/**",
			"data-model/schema.ts",
			"env.cue",
			"read-model/schema.ts",
			"service.cue",
			"write-model/*.ts",
		]
	}
}
