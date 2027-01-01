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
	svc_people_biographies "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/people-biographies:cuenv"
	svc_people_links "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/people-links:cuenv"
	svc_show_hosts "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/show-hosts:cuenv"
	svc_show_seasons "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/show-seasons:cuenv"
	svc_shows "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/shows:cuenv"
	svc_supporters "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/supporters:cuenv"
	svc_technologies "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/technologies:cuenv"
	svc_testimonials "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/testimonials:cuenv"
	svc_transcription_terms "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/transcription-terms:cuenv"
	svc_video_channels "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/video-channels:cuenv"
	svc_video_guests "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/video-guests:cuenv"
	svc_video_technologies "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/video-technologies:cuenv"
	svc_videos "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/videos:cuenv"
	svc_watch_history "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/watch-history:cuenv"
)

schema.#Project

name:        "rawkode-academy-platform-deploy"
displayName: "Platform deploy"

// Production deploy pipelines on Tartan for all 30 #PlatformService Workers
// (`content`, `brackets`, `video-collaborations`, Batch 1's 14 services:
// `achievements`, `adrs`, `casting-credits`, `changelog`, `chapters`,
// `collaboration-reviews`, `courses`, `email-preferences`, `emoji-reactions`,
// `episodes`, `leaderboard`, `news`, `people`, and `watch-history`, plus
// Batch 2's final 13 read-model services: `people-biographies`, `people-links`,
// `show-hosts`, `show-seasons`, `shows`, `supporters`, `technologies`,
// `testimonials`, `transcription-terms`, `video-channels`, `video-guests`,
// `video-technologies`, and `videos`).
// Lives outside projects/rawkode.academy/ because projects/rawkode.academy/env.cue
// binds 1Password references in `environment: production`, which Tartan jobs
// cannot read; Tartan deploy tasks read Infisical with their own token instead
// (deploys.#Worker).
//
// `content`, `brackets`, `video-collaborations`, and the 14 Batch 1 services
// run on pushes to `main` and manual dispatch in `production`, replacing their
// 34 retired GitHub Actions workflows. The 13 Batch 2 read-model services
// remain manual-only trials until their supervised manual runs pass and a
// follow-up cutover PR retires their GitHub Actions workflows.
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
// Batch 2 services (final 13 read-model D1 services under
// projects/rawkode.academy/platform/, completing all 30 #PlatformService
// Workers; none require ALSO_INSTALL):
//  - `people-biographies` (`6ae3c7be-86f1-4385-9d07-629969b0f950`)
//  - `people-links` (`a9fd441c-34f3-4f1d-a4c0-875d2716e694`)
//  - `show-hosts` (`e5252389-4324-4745-a70d-d18e0f03ccff`)
//  - `show-seasons` (`bc6ea90b-bda4-495a-83ab-c92be2310e43`)
//  - `shows` (`533025e2-2267-41e8-bf38-ad171a0d9de4`)
//  - `supporters` (`e1527293-b2d5-4c7f-8d23-5e8bac24f206`)
//  - `technologies` (`4671b796-cdc8-4a4e-aa58-4e10eb24b67d`)
//  - `testimonials` (`403fd630-ebee-4fd5-8a26-00336319895a`)
//  - `transcription-terms` (`0466023a-da45-4b6e-8aed-d638c790be62`)
//  - `video-channels` (`00e10bc1-5c76-45ac-9b4d-a2f14dcbfd15`)
//  - `video-guests` (`97e8a081-fec7-42fe-bf2f-9d7527654bff`)
//  - `video-technologies` (`fcbbfbca-d078-49a5-b9cb-edf6b17592a0`)
//  - `videos` (`0e96020b-eb03-456c-a593-fa73f2e845d4`)
//
// Rollback:
//  - For the 17 active Batch 1 services (`content`, `brackets`,
//    `video-collaborations`, and `_batch1`), roll back the Worker with
//    `bun x wrangler rollback --name <worker>` from the service directory with
//    CLOUDFLARE_ACCOUNT_ID and CLOUDFLARE_API_TOKEN set, or `git revert` the
//    cutover commit and run a manual GitHub deploy.
//  - For the 13 Batch 2 trial services (`_batch2`), re-run each service's
//    active GitHub Actions `*-default.yml` workflow prior to cutover, or roll
//    back the Worker with `bun x wrangler rollback --name <worker>`.
//  - D1 migrations applied by `wrangler d1 migrations apply` for all
//    D1-backed services (`brackets`, `video-collaborations`, and every Batch 1
//    and Batch 2 service) are forward-only; rolling back Worker code does not
//    revert applied schema or data migrations.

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
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t.content]
	}
	brackets: {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t.brackets]
	}
	"video-collaborations": {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t."video-collaborations"]
	}
	for name, _ in _batch1 {
		(name): {
			providers:   ["tartan"]
			environment: "production"
			when: {
				branch:        ["main"]
				defaultBranch: true
				manual:        true
			}
			tasks: [_t[name]]
		}
	}
	for name, _ in _batch2 {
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

	for name, svc in _batch2 {
		(name): schema.#Task & {
			description: "Apply D1 migrations and deploy platform-\(name)-read-model to Cloudflare Workers"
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
			env: _workerEnv
			inputs: [schema.#ModuleFiles & {
				paths: list.Concat([
					_commonInputs,
					[for file in _batch2ReadOnlyFiles {"projects/rawkode.academy/platform/\(name)/\(file)"}],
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

let _batch2ReadOnlyFiles = [
	"data-model/client.ts",
	"data-model/migrations/**",
	"data-model/schema.ts",
	"env.cue",
	"read-model/schema.ts",
	"service.cue",
]

// Batch 2 #PlatformService trials (final 13 read-model D1 services). Each entry
// unifies directly against its generated `tasks.ciDeploy` so any command change
// fails `cue vet`.
let _batch2 = {
	"people-biographies":  {deploy: svc_people_biographies.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}}
	"people-links":        {deploy: svc_people_links.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}}
	"show-hosts":          {deploy: svc_show_hosts.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}}
	"show-seasons":        {deploy: svc_show_seasons.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}}
	shows:                 {deploy: svc_shows.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}}
	supporters:            {deploy: svc_supporters.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}}
	technologies:          {deploy: svc_technologies.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}}
	testimonials:          {deploy: svc_testimonials.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}}
	"transcription-terms": {deploy: svc_transcription_terms.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}}
	"video-channels":      {deploy: svc_video_channels.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}}
	"video-guests":        {deploy: svc_video_guests.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}}
	"video-technologies":  {deploy: svc_video_technologies.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}}
	videos:                {deploy: svc_videos.tasks.ciDeploy & {command: "sh", args: ["-c", _d1ReadCmd]}}
}
