package cuenv

import (
	"list"
	"strings"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/infrastructure/deploys"
	collaboration_publisher "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/collaboration-publisher:cuenv"
	email_service "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/email-service:cuenv"
	image_service "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/image-service:cuenv"
	notifications "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/notifications:cuenv"
	studio_recording_ingest "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/studio-recording-ingest:cuenv"
	transcriptions "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/transcriptions:cuenv"
	video_thumbnails "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/video-thumbnails:cuenv"
	video_updates "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/video-updates:cuenv"
	rawkode_tools_mcp "github.com/rawkode-academy/rawkode-academy/projects/rawkode.tools/mcp:cuenv"
)

schema.#Project

name:        "rawkode-academy-custom-deploy"
displayName: "Custom deploy"

// Production deploy pipelines on Tartan for custom Cloudflare Workers.
// Lives outside projects/rawkode.academy/ because projects/rawkode.academy/env.cue
// binds 1Password references in `environment: production`, which Tartan jobs
// cannot read; Tartan deploy tasks read Infisical with their own token instead
// (deploys.#Worker / deploys.#Secret).
//
// `email-service`, `collaboration-publisher`, `image-service`, `video-thumbnails`,
// `transcriptions`, `video-updates`, `studio-recording-ingest`, and
// `rawkode-tools-mcp` run on pushes to `main` and manual dispatch in `production`,
// replacing their retired GitHub Actions workflows. `notifications` remains
// manual-only until `rawkode-academy-studio-default.yml` (which watches
// `projects/rawkode.academy/platform/notifications/**`) is retired.
//
// Pipelines:
//  - `email-service`: projects/rawkode.academy/platform/email-service
//    (`platform-email-service-rpc`, `bun x cf deploy --no-provision`).
//  - `collaboration-publisher`: projects/rawkode.academy/platform/collaboration-publisher
//    (strips both GitHub `nix shell` wrappers from `deploy` after `check`).
//  - `image-service`: projects/rawkode.academy/platform/image-service
//    (`test`, `build`, `wrangler deploy --config ./dist/server/wrangler.json`).
//  - `notifications`: projects/rawkode.academy/platform/notifications
//    (D1 migrate, queue ensure for `rawkode-academy-notifications`, deploy).
//  - `video-thumbnails`: projects/rawkode.academy/platform/video-thumbnails
//    (`check`, `test`, `deploy`, `trigger:missing`).
//  - `transcriptions`: projects/rawkode.academy/platform/transcriptions
//    (strips `nix shell` wrapper from `deploy`; keeps `transcriptions/env.cue`
//    untouched for `tools/academy-service-checks/bundles.cue`).
//  - `video-updates`: projects/rawkode.academy/platform/video-updates
//    (replaces the 1Password `CACHE_INVALIDATION_TOKEN` reference with
//    Infisical `/projects/deploys/CACHE_INVALIDATION_TOKEN` via deploys.#Secret
//    and installs `@rawkodeacademy/rich-text` via `ALSO_INSTALL`).
//  - `studio-recording-ingest`: projects/rawkode.academy/platform/studio-recording-ingest
//    (`check`, `test`, `deploy:dry-run`, D1 migrate, `wrangler deploy`).
//  - `rawkode-tools-mcp`: projects/rawkode.tools/mcp (standalone `npm ci`
//    outside the Bun workspace; reads `BASIN_SQL_TOKEN` from Infisical
//    `/projects/rawkode-tools/mcp`, granted to `ci_identity` via `ci_role` in
//    `infrastructure/bootstrap/infrastructure.cue`).
//  - `rawkode-tools-mcp-preview`: manual-only read-only trial pipeline for
//    `projects/rawkode.tools/mcp/scripts/preview-guest.ts` (reads
//    `BASIN_SQL_TOKEN` from `/projects/rawkode-tools/mcp`, scrubs
//    `CLOUDFLARE_API_TOKEN` from both `npm ci` and the preview script;
//    `rawkode-tools-mcp-preview.yml` remains active until a supervised manual
//    run passes).
//
// Rollback:
//  - For active pipelines, roll back the Worker with
//    `bun x wrangler rollback --name <worker>` (or `npx wrangler rollback` for
//    `rawkode-tools-mcp`) from the service directory with CLOUDFLARE_ACCOUNT_ID
//    and CLOUDFLARE_API_TOKEN set, or `git revert` the cutover commit and run a
//    manual GitHub deploy.
//  - For `notifications`, re-run `rawkode-academy-platform-notifications-default.yml`
//    while it remains active prior to cutover.
//  - D1 migrations applied by `wrangler d1 migrations apply` for
//    `notifications` (`platform-notifications`) and `studio-recording-ingest`
//    (`platform-studio-recording-ingest`) are forward-only; rolling back Worker
//    code does not revert applied schema or data migrations.

let _t = tasks

// Deployed by Tartan: credentials come from Infisical, not 1Password.
_ownEnvironment:     true
_ownCloudflareToken: true

env: {
	CLOUDFLARE_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce"
	environment: production: deploys.#Worker
}

ci: pipelines: {
	"email-service": {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t."email-service"]
	}
	"collaboration-publisher": {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t."collaboration-publisher"]
	}
	"image-service": {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t."image-service"]
	}
	notifications: {
		providers:   ["tartan"]
		environment: "production"
		when: manual: true
		tasks: [_t.notifications]
	}
	"video-thumbnails": {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t."video-thumbnails"]
	}
	transcriptions: {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t.transcriptions]
	}
	"video-updates": {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t."video-updates"]
	}
	"studio-recording-ingest": {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t."studio-recording-ingest"]
	}
	"rawkode-tools-mcp": {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t."rawkode-tools-mcp"]
	}
	"rawkode-tools-mcp-preview": {
		providers:   ["tartan"]
		environment: "production"
		// Manual only for the trial: landing this change starts no run.
		when: manual: true
		tasks: [_t."rawkode-tools-mcp-preview"]
	}
}

tasks: [string]: hermetic: false

let _nixPrefix = "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c "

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

let _commonInputs = list.Concat([deploys.#WorkspaceFiles, [
	"cue.mod/module.cue",
	"env.cue",
	"infrastructure/deploys/deploys.cue",
	"tools/custom-deploy/env.cue",
]])

let _mcpCommonInputs = [
	"cue.mod/module.cue",
	"env.cue",
	"infrastructure/deploys/deploys.cue",
	"infrastructure/login-check/infisical-secret.sh",
	"tools/custom-deploy/env.cue",
]

// Unify against each project's own task definitions so command or wrapper
// changes in those env.cue files fail `cue vet`.
let _emailServiceDeploy = email_service.tasks.deploy & {
	command: "bun"
	args:    ["x", "cf", "deploy", "--no-provision"]
}
let _emailServiceCmd = strings.Join(list.Concat([[_emailServiceDeploy.command], _emailServiceDeploy.args]), " ") & "bun x cf deploy --no-provision"

// collaboration-publisher/env.cue embeds _nixPrefix twice in tasks.deploy.args[1].
let _collabCheck = collaboration_publisher.tasks.check & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _collabDeploy = collaboration_publisher.tasks.deploy & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _collabCmd = strings.Join([
	strings.TrimPrefix(_collabCheck.args[1], _nixPrefix),
	strings.Replace(_collabDeploy.args[1], _nixPrefix, "", -1),
], " && ") & "bun run check && bun run test && bun x wrangler deploy" & !~"nix shell"

let _imageTest = image_service.tasks.test & {
	command: "sh"
	args:    ["-c", "bun run test"]
}
let _imageBuild = image_service.tasks.build & {
	command: "sh"
	args:    ["-c", "bun run build"]
}
let _imageDeploy = image_service.tasks.deploy.main & {
	command: "sh"
	args:    ["-c", "bun x wrangler deploy --config ./dist/server/wrangler.json"]
}
let _imageCmd = strings.Join([
	_imageTest.args[1],
	_imageBuild.args[1],
	_imageDeploy.args[1],
], " && ") & "bun run test && bun run build && bun x wrangler deploy --config ./dist/server/wrangler.json"

let _notifCheck = notifications.tasks.check & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _notifTest = notifications.tasks.test & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _notifMigrate = notifications.tasks.migrate & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _notifQueues = notifications.tasks.queues.ensure & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _notifQueueNames = _notifQueues.env.CLOUDFLARE_QUEUE_NAMES & "rawkode-academy-notifications"
let _notifDeploy = notifications.tasks.deploy.main & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _notifCmd = strings.Join([
	strings.TrimPrefix(_notifCheck.args[1], _nixPrefix),
	strings.TrimPrefix(_notifTest.args[1], _nixPrefix),
	strings.TrimPrefix(_notifMigrate.args[1], _nixPrefix),
	strings.TrimPrefix(_notifQueues.args[1], _nixPrefix),
	strings.TrimPrefix(_notifDeploy.args[1], _nixPrefix),
], " && ") & "bun run check && bun run test && bun run migrate && bun run queues:ensure && bun run deploy" & !~"nix shell"

let _thumbsCheck = video_thumbnails.tasks.check & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _thumbsTest = video_thumbnails.tasks.test & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _thumbsDeploy = video_thumbnails.tasks.deploy.main & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _thumbsSchedule = video_thumbnails.tasks."schedule-missing" & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _thumbsCmd = strings.Join([
	strings.TrimPrefix(_thumbsCheck.args[1], _nixPrefix),
	strings.TrimPrefix(_thumbsTest.args[1], _nixPrefix),
	strings.TrimPrefix(_thumbsDeploy.args[1], _nixPrefix),
	strings.TrimPrefix(_thumbsSchedule.args[1], _nixPrefix),
], " && ") & "bun run check && bun run test && bun run deploy && bun run trigger:missing" & !~"nix shell"

// transcriptions/env.cue uses command: "/bin/sh".
let _transcriptionsDeploy = transcriptions.tasks.deploy & {
	command: "/bin/sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _transcriptionsCmd = strings.TrimPrefix(_transcriptionsDeploy.args[1], _nixPrefix) & "bun x wrangler deploy --config ./wrangler.jsonc" & !~"nix shell"

// Extract only the command string from video-updates so its 1Password env ref
// is not pulled into this project; CACHE_INVALIDATION_TOKEN comes from Infisical.
let _videoUpdatesDeploy = video_updates.tasks.deploy & {
	command: "sh"
	args:    ["-c", string & !~"nix shell"]
}
let _videoUpdatesCmd = _videoUpdatesDeploy.args[1]

let _ingestCheck = studio_recording_ingest.tasks.check & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _ingestTest = studio_recording_ingest.tasks.test & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _ingestDryRun = studio_recording_ingest.tasks.deploy."dry-run" & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _ingestMigrate = studio_recording_ingest.tasks.migrations.remote & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _ingestDeploy = studio_recording_ingest.tasks.deploy.main & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _ingestCmd = strings.Join([
	strings.TrimPrefix(_ingestCheck.args[1], _nixPrefix),
	strings.TrimPrefix(_ingestTest.args[1], _nixPrefix),
	strings.TrimPrefix(_ingestDryRun.args[1], _nixPrefix),
	strings.TrimPrefix(_ingestMigrate.args[1], _nixPrefix),
	strings.TrimPrefix(_ingestDeploy.args[1], _nixPrefix),
], " && ") & "bun run check && bun run test && bun run deploy:dry-run && bun x wrangler d1 migrations apply platform-studio-recording-ingest --remote && bun x wrangler deploy --config ./wrangler.jsonc" & !~"nix shell"

let _mcpExpectedCmd = "npm ci --workspaces=false --no-audit --no-fund >/dev/null && npm test --workspaces=false && npx --no-install wrangler deploy --secrets-file secrets.env"
let _mcpDeploy = rawkode_tools_mcp.tasks.deploy & {
	command: "sh"
	args:    ["-c", _mcpExpectedCmd]
}
let _mcpParts = strings.Split(_mcpDeploy.args[1], " && ")

let _mcpPreviewExpectedCmd = "npm ci --workspaces=false --no-audit --no-fund >/dev/null && node --experimental-transform-types scripts/preview-guest.ts icepuma"
let _mcpPreview = rawkode_tools_mcp.tasks.preview & {
	command: "sh"
	args:    ["-c", _mcpPreviewExpectedCmd]
}
let _mcpPreviewParts = strings.Split(_mcpPreview.args[1], " && ")

// Sibling services whose D1 migrations video-updates/test/env.ts replays.
let _videoUpdatesMigrationServices = [
	"videos",
	"people",
	"people-links",
	"technologies",
	"shows",
	"episodes",
	"courses",
	"casting-credits",
	"video-guests",
	"video-technologies",
	"chapters",
	"video-collaborations",
	"video-channels",
]

let _emailServiceInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/platform/email-service/cloudflare.config.ts",
		"projects/rawkode.academy/platform/email-service/env.cue",
		"projects/rawkode.academy/platform/email-service/package.json",
		"projects/rawkode.academy/platform/email-service/rpc/**",
		"projects/rawkode.academy/platform/email-service/tsconfig.json",
	]])
}

let _collabInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/platform/collaboration-reviews/data-model/migrations/**",
		"projects/rawkode.academy/platform/studio-recording-ingest/package.json",
		"projects/rawkode.academy/platform/studio-recording-ingest/src/contracts.ts",
		"projects/rawkode.academy/platform/studio-recording-ingest/tsconfig.json",
		"projects/rawkode.academy/platform/collaboration-publisher/env.cue",
		"projects/rawkode.academy/platform/collaboration-publisher/package.json",
		"projects/rawkode.academy/platform/collaboration-publisher/src/**",
		"projects/rawkode.academy/platform/collaboration-publisher/tests/**",
		"projects/rawkode.academy/platform/collaboration-publisher/tsconfig.json",
		"projects/rawkode.academy/platform/collaboration-publisher/wrangler.jsonc",
	]])
}

let _imageInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/platform/image-service/astro.config.ts",
		"projects/rawkode.academy/platform/image-service/env.cue",
		"projects/rawkode.academy/platform/image-service/package.json",
		"projects/rawkode.academy/platform/image-service/src/**",
		"projects/rawkode.academy/platform/image-service/tsconfig.json",
		"projects/rawkode.academy/platform/image-service/vitest.config.ts",
		"projects/rawkode.academy/platform/image-service/wrangler.jsonc",
	]])
}

let _notifInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/platform/notifications/data-model/**",
		"projects/rawkode.academy/platform/notifications/env.cue",
		"projects/rawkode.academy/platform/notifications/package.json",
		"projects/rawkode.academy/platform/notifications/scripts/**",
		"projects/rawkode.academy/platform/notifications/src/**",
		"projects/rawkode.academy/platform/notifications/tests/**",
		"projects/rawkode.academy/platform/notifications/tsconfig.json",
		"projects/rawkode.academy/platform/notifications/wrangler.jsonc",
	]])
}

let _thumbsInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/platform/video-thumbnails/env.cue",
		"projects/rawkode.academy/platform/video-thumbnails/package.json",
		"projects/rawkode.academy/platform/video-thumbnails/scripts/**",
		"projects/rawkode.academy/platform/video-thumbnails/src/**",
		"projects/rawkode.academy/platform/video-thumbnails/tests/**",
		"projects/rawkode.academy/platform/video-thumbnails/tsconfig.json",
		"projects/rawkode.academy/platform/video-thumbnails/wrangler.jsonc",
	]])
}

let _transcriptionsInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/platform/transcriptions/env.cue",
		"projects/rawkode.academy/platform/transcriptions/package.json",
		"projects/rawkode.academy/platform/transcriptions/src/**",
		"projects/rawkode.academy/platform/transcriptions/tsconfig.json",
		"projects/rawkode.academy/platform/transcriptions/wrangler.jsonc",
	]])
}

let _videoUpdatesInputs = schema.#ModuleFiles & {
	paths: list.Concat([
		_commonInputs,
		[
			"packages/rich-text/package.json",
			"packages/rich-text/src/**",
			"projects/rawkode.academy/platform/video-updates/env.cue",
			"projects/rawkode.academy/platform/video-updates/package.json",
			"projects/rawkode.academy/platform/video-updates/secrets.env",
			"projects/rawkode.academy/platform/video-updates/src/**",
			"projects/rawkode.academy/platform/video-updates/test/**",
			"projects/rawkode.academy/platform/video-updates/tsconfig.json",
			"projects/rawkode.academy/platform/video-updates/wrangler.jsonc",
		],
		[for service in _videoUpdatesMigrationServices {"projects/rawkode.academy/platform/\(service)/data-model/migrations/**"}],
	])
}

let _ingestInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/platform/studio-recording-ingest/data-model/**",
		"projects/rawkode.academy/platform/studio-recording-ingest/env.cue",
		"projects/rawkode.academy/platform/studio-recording-ingest/package.json",
		"projects/rawkode.academy/platform/studio-recording-ingest/scripts/**",
		"projects/rawkode.academy/platform/studio-recording-ingest/src/**",
		"projects/rawkode.academy/platform/studio-recording-ingest/tests/**",
		"projects/rawkode.academy/platform/studio-recording-ingest/tsconfig.json",
		"projects/rawkode.academy/platform/studio-recording-ingest/wrangler.jsonc",
	]])
}

let _mcpInputs = schema.#ModuleFiles & {
	paths: list.Concat([_mcpCommonInputs, [
		"packages/guest-scope/index.ts",
		"projects/rawkode.tools/mcp/env.cue",
		"projects/rawkode.tools/mcp/package-lock.json",
		"projects/rawkode.tools/mcp/package.json",
		"projects/rawkode.tools/mcp/secrets.d.ts",
		"projects/rawkode.tools/mcp/secrets.env",
		"projects/rawkode.tools/mcp/src/**",
		"projects/rawkode.tools/mcp/test/**",
		"projects/rawkode.tools/mcp/tsconfig.json",
		"projects/rawkode.tools/mcp/wrangler.jsonc",
	]])
}

let _mcpPreviewInputs = schema.#ModuleFiles & {
	paths: list.Concat([_mcpCommonInputs, [
		"packages/guest-scope/index.ts",
		"projects/rawkode.tools/mcp/env.cue",
		"projects/rawkode.tools/mcp/package-lock.json",
		"projects/rawkode.tools/mcp/package.json",
		"projects/rawkode.tools/mcp/scripts/preview-guest.ts",
		"projects/rawkode.tools/mcp/src/**",
		"projects/rawkode.tools/mcp/tsconfig.json",
	]])
}

tasks: {
	"email-service": schema.#Task & {
		description: "Deploy platform-email-service-rpc to Cloudflare Workers"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.academy/platform/email-service"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
				""",
			"email-service",
			_emailServiceCmd,
		]
		env:    _workerEnv
		inputs: [_emailServiceInputs]
	}

	"collaboration-publisher": schema.#Task & {
		description: "Check, test, and deploy platform-collaboration-publisher to Cloudflare Workers"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.academy/platform/collaboration-publisher"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
				""",
			"collaboration-publisher",
			_collabCmd,
		]
		env:    _workerEnv
		inputs: [_collabInputs]
	}

	"image-service": schema.#Task & {
		description: "Test, build, and deploy rawkode-academy-image-service to Cloudflare Workers"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.academy/platform/image-service"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
				""",
			"image-service",
			_imageCmd,
		]
		env:    _astroWorkerEnv
		inputs: [_imageInputs]
	}

	notifications: schema.#Task & {
		description: "Check, test, migrate D1, ensure queues, and deploy platform-notifications"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.academy/platform/notifications"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
				""",
			"notifications",
			_notifCmd,
		]
		env: _workerEnv & {
			CLOUDFLARE_QUEUE_NAMES: _notifQueueNames
		}
		inputs: [_notifInputs]
	}

	"video-thumbnails": schema.#Task & {
		description: "Check, test, deploy video-thumbnails, and trigger missing thumbnails"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.academy/platform/video-thumbnails"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
				""",
			"video-thumbnails",
			_thumbsCmd,
		]
		env:    _workerEnv
		inputs: [_thumbsInputs]
	}

	transcriptions: schema.#Task & {
		description: "Deploy transcriptions to Cloudflare Workers"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.academy/platform/transcriptions"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
				""",
			"transcriptions",
			_transcriptionsCmd,
		]
		env:    _workerEnv
		inputs: [_transcriptionsInputs]
	}

	"video-updates": schema.#Task & {
		description: "Check, test, ensure queues, and deploy platform-video-updates"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.academy/platform/video-updates"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
				""",
			"video-updates",
			_videoUpdatesCmd,
		]
		env: _workerEnv & {
			// Install @rawkodeacademy/rich-text alongside video-updates on a fresh checkout.
			ALSO_INSTALL:             "packages/rich-text"
			CACHE_INVALIDATION_TOKEN: deploys.#Secret & {#folder: "/projects/deploys", #name: "CACHE_INVALIDATION_TOKEN"}
		}
		inputs: [_videoUpdatesInputs]
	}

	"studio-recording-ingest": schema.#Task & {
		description: "Check, test, dry-run, migrate D1, and deploy platform-studio-recording-ingest"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.academy/platform/studio-recording-ingest"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
				""",
			"studio-recording-ingest",
			_ingestCmd,
		]
		env:    _workerEnv
		inputs: [_ingestInputs]
	}

	"rawkode-tools-mcp": schema.#Task & {
		description: "Install npm deps, test, and deploy rawkode-tools-mcp with secrets from Infisical"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.tools/mcp"
				export npm_config_offline=false
				export npm_config_cache="${TMPDIR:-$HOME/.cache}/npm"
				env -u CLOUDFLARE_API_TOKEN -u BASIN_SQL_TOKEN sh -ec "$1"
				env -u CLOUDFLARE_API_TOKEN -u BASIN_SQL_TOKEN sh -ec "$2"
				exec sh -ec "$3"
				""",
			"rawkode-tools-mcp",
			_mcpParts[0],
			_mcpParts[1],
			_mcpParts[2],
		]
		env: _workerEnv & {
			BASIN_SQL_TOKEN: deploys.#Secret & {#folder: "/projects/rawkode-tools/mcp", #name: "BASIN_SQL_TOKEN"}
		}
		inputs: [_mcpInputs]
	}

	"rawkode-tools-mcp-preview": schema.#Task & {
		description: "Install npm deps and run read-only rawkode-tools-mcp guest preview with BASIN_SQL_TOKEN from Infisical"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.tools/mcp"
				export npm_config_offline=false
				export npm_config_cache="${TMPDIR:-$HOME/.cache}/npm"
				env -u CLOUDFLARE_API_TOKEN -u BASIN_SQL_TOKEN sh -ec "$1"
				exec env -u CLOUDFLARE_API_TOKEN sh -ec "$2"
				""",
			"rawkode-tools-mcp-preview",
			_mcpPreviewParts[0],
			_mcpPreviewParts[1],
		]
		env: {
			BASIN_SQL_TOKEN: deploys.#Secret & {#folder: "/projects/rawkode-tools/mcp", #name: "BASIN_SQL_TOKEN"}
		}
		inputs: [_mcpPreviewInputs]
	}
}
