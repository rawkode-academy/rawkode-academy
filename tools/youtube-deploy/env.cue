package cuenv

import (
	"list"
	"strings"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/infrastructure/deploys"
	svc_youtube_control "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/youtube-control:cuenv"
	svc_youtube_sync "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/youtube-sync:cuenv"
)

schema.#Project

name:        "rawkode-academy-youtube-deploy"
displayName: "YouTube deploy"

// Production deploy and ops pipelines on Tartan for the YouTube analytics
// (`youtube-control`) and metadata sync (`youtube-sync`) Workers. Lives
// outside projects/rawkode.academy/ because projects/rawkode.academy/env.cue
// binds 1Password references in `environment: production`, which Tartan jobs
// cannot read; Tartan tasks read Infisical via deploys.#Worker / deploys.#Secret.
//
// `youtube-control-deploy` and `youtube-sync-deploy` run on pushes to `main`
// and manual dispatch in `production`, replacing their retired GitHub Actions
// workflows. `youtube-control-verify`, `youtube-control-inspect`,
// `youtube-sync-plan`, and `youtube-sync-apply` run on manual dispatch in
// `production`, replacing their retired GitHub Actions `workflow_dispatch`
// workflows.
//
// Pipelines:
//  - `youtube-control-deploy`: projects/rawkode.academy/platform/youtube-control
//    (standalone `npm ci`, `npm test`, `wrangler deploy --secrets-file secrets.env`
//    with Google OAuth and Basin SQL secrets from Infisical
//    `/projects/rawkode-academy/platform/youtube-control`).
//  - `youtube-control-verify`: projects/rawkode.academy/platform/youtube-control
//    (standalone `npm ci`, `scripts/verify.sh` to trigger today's sync/backfill
//    Workflows and verify analytics lake rows via Basin SQL).
//  - `youtube-control-inspect`: projects/rawkode.academy/platform/youtube-control
//    (read-only `scripts/inspect-likes.sh` Basin SQL query).
//  - `youtube-sync-deploy`: projects/rawkode.academy/platform/youtube-sync
//    (standalone `npm ci`, `npm test`, D1 migrations on `platform-youtube-sync`,
//    queue ensure for `platform-youtube-sync{,-dlq}` and
//    `platform-video-updated{,-dlq}`, `wrangler deploy --secrets-file secrets.env`
//    with Google OAuth and admin token secrets from Infisical
//    `/projects/rawkode-academy/platform/youtube-sync`).
//  - `youtube-sync-plan`: projects/rawkode.academy/platform/youtube-sync
//    (`scripts/call.sh plan`; reads live YouTube, stores plan in D1, prints report).
//  - `youtube-sync-apply`: projects/rawkode.academy/platform/youtube-sync
//    (`scripts/call.sh apply`; applies what `apply.json` allows from latest plan).
//
// Local-only tasks intentionally omitted:
//  - `consent` in both projects requires interactive browser OAuth consent and
//    1Password credentials (`op://`) to write tokens into Infisical.
//  - `backfill` in `youtube-control` is a parameterized local-only task.
//
// Rollback:
//  - Roll back either Worker with `npx wrangler rollback` from the service
//    directory with CLOUDFLARE_ACCOUNT_ID and CLOUDFLARE_API_TOKEN set, or
//    `git revert` the cutover commit and run a manual GitHub deploy.
//  - D1 migrations applied by `wrangler d1 migrations apply DB --remote` for
//    `youtube-sync` (`platform-youtube-sync`) are forward-only; rolling back
//    Worker code does not revert applied schema or data migrations.

let _t = tasks

// Deployed and operated by Tartan: credentials come from Infisical, not 1Password.
_ownEnvironment:     true
_ownCloudflareToken: true

// Account ID is non-secret and shared by wrangler and Basin SQL queries.
// CLOUDFLARE_API_TOKEN is scoped only to tasks that invoke wrangler so
// read-only / worker-API ops tasks follow least privilege.
env: CLOUDFLARE_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce"

ci: pipelines: {
	"youtube-control-deploy": {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t."youtube-control-deploy"]
	}
	"youtube-control-verify": {
		providers:   ["tartan"]
		environment: "production"
		when: manual: true
		tasks: [_t."youtube-control-verify"]
	}
	"youtube-control-inspect": {
		providers:   ["tartan"]
		environment: "production"
		when: manual: true
		tasks: [_t."youtube-control-inspect"]
	}
	"youtube-sync-deploy": {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t."youtube-sync-deploy"]
	}
	"youtube-sync-plan": {
		providers:   ["tartan"]
		environment: "production"
		when: manual: true
		tasks: [_t."youtube-sync-plan"]
	}
	"youtube-sync-apply": {
		providers:   ["tartan"]
		environment: "production"
		when: manual: true
		tasks: [_t."youtube-sync-apply"]
	}
}

tasks: [string]: hermetic: false

// Pinned nixpkgs matching infrastructure/deploys/deploys.cue so curl and jq are
// available to ops scripts even though the root flake.nix omits them.
let _nixpkgs = "github:NixOS/nixpkgs/5845f98838c97f955775009bea141c8e442b692c?narHash=sha256-9VCZAHS3oQT7vzDKhjNkBHUmtvBx/83xRaDsR0+qYyc="

let _controlSecretFolder = "/projects/rawkode-academy/platform/youtube-control"
let _syncSecretFolder = "/projects/rawkode-academy/platform/youtube-sync"

let _workerEnv = {
	WRANGLER_SEND_METRICS:                 "false"
	WRANGLER_LOAD_DOT_ENV:                 "false"
	CLOUDFLARE_LOAD_DEV_VARS_FROM_DOT_ENV: "false"
	CLOUDFLARE_CF_FETCH_ENABLED:           "false"
}

let _commonInputs = [
	"cue.mod/module.cue",
	"env.cue",
	"infrastructure/deploys/deploys.cue",
	"infrastructure/login-check/infisical-secret.sh",
	"tools/youtube-deploy/env.cue",
]

// Unify against each project's own task definitions so command changes in
// those env.cue files fail `cue vet`.
let _controlDeployExpected = "npm ci --workspaces=false --no-audit --no-fund >/dev/null && npm test --workspaces=false && npx --no-install wrangler deploy --secrets-file secrets.env"
let _controlDeploy = svc_youtube_control.tasks.deploy & {
	command: "sh"
	args:    ["-c", _controlDeployExpected]
}
let _controlDeployParts = strings.Split(_controlDeploy.args[1], " && ")

let _controlVerifyExpected = "npm ci --workspaces=false --no-audit --no-fund >/dev/null && bash scripts/verify.sh"
let _controlVerify = svc_youtube_control.tasks.verify & {
	command: "bash"
	args:    ["-c", _controlVerifyExpected]
}
let _controlVerifyParts = strings.Split(_controlVerify.args[1], " && ")

let _controlInspect = svc_youtube_control.tasks.inspect & {
	command: "bash"
	args:    ["scripts/inspect-likes.sh"]
}

let _syncDeployExpected = "npm ci --workspaces=false --no-audit --no-fund >/dev/null && npm test --workspaces=false && npx --no-install wrangler d1 migrations apply DB --remote && for q in platform-youtube-sync platform-youtube-sync-dlq platform-video-updated platform-video-updated-dlq; do npx --no-install wrangler queues info $q >/dev/null 2>&1 || npx --no-install wrangler queues create $q; done && npx --no-install wrangler deploy --secrets-file secrets.env"
let _syncDeploy = svc_youtube_sync.tasks.deploy & {
	command: "sh"
	args:    ["-c", _syncDeployExpected]
}
let _syncDeployParts = strings.Split(_syncDeploy.args[1], " && ")
let _syncDeployApplyCmd = strings.Join([
	_syncDeployParts[2],
	_syncDeployParts[3],
	_syncDeployParts[4],
], " && ")

let _syncPlan = svc_youtube_sync.tasks.plan & {
	command: "bash"
	args:    ["scripts/call.sh", "plan"]
}

let _syncApply = svc_youtube_sync.tasks.apply & {
	command: "bash"
	args:    ["scripts/call.sh", "apply"]
}

let _controlDeployInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/platform/youtube-control/env.cue",
		"projects/rawkode.academy/platform/youtube-control/package-lock.json",
		"projects/rawkode.academy/platform/youtube-control/package.json",
		"projects/rawkode.academy/platform/youtube-control/scripts/monitor.ts",
		"projects/rawkode.academy/platform/youtube-control/secrets.d.ts",
		"projects/rawkode.academy/platform/youtube-control/secrets.env",
		"projects/rawkode.academy/platform/youtube-control/src/**",
		"projects/rawkode.academy/platform/youtube-control/test/**",
		"projects/rawkode.academy/platform/youtube-control/tsconfig.json",
		"projects/rawkode.academy/platform/youtube-control/wrangler.jsonc",
	]])
}

let _controlVerifyInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/platform/youtube-control/env.cue",
		"projects/rawkode.academy/platform/youtube-control/package-lock.json",
		"projects/rawkode.academy/platform/youtube-control/package.json",
		"projects/rawkode.academy/platform/youtube-control/scripts/verify.sh",
		"projects/rawkode.academy/platform/youtube-control/wrangler.jsonc",
	]])
}

let _controlInspectInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/platform/youtube-control/env.cue",
		"projects/rawkode.academy/platform/youtube-control/scripts/inspect-likes.sh",
	]])
}

let _syncDeployInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/platform/youtube-sync/env.cue",
		"projects/rawkode.academy/platform/youtube-sync/migrations/**",
		"projects/rawkode.academy/platform/youtube-sync/package-lock.json",
		"projects/rawkode.academy/platform/youtube-sync/package.json",
		"projects/rawkode.academy/platform/youtube-sync/scripts/monitor.ts",
		"projects/rawkode.academy/platform/youtube-sync/secrets.d.ts",
		"projects/rawkode.academy/platform/youtube-sync/secrets.env",
		"projects/rawkode.academy/platform/youtube-sync/src/**",
		"projects/rawkode.academy/platform/youtube-sync/test/**",
		"projects/rawkode.academy/platform/youtube-sync/tsconfig.json",
		"projects/rawkode.academy/platform/youtube-sync/wrangler.jsonc",
	]])
}

let _syncOpsInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/platform/youtube-sync/apply.json",
		"projects/rawkode.academy/platform/youtube-sync/env.cue",
		"projects/rawkode.academy/platform/youtube-sync/scripts/call.sh",
	]])
}

tasks: {
	"youtube-control-deploy": schema.#Task & {
		description: "Install npm deps, test, and deploy rawkode-academy-youtube-analytics with secrets from Infisical"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.academy/platform/youtube-control"
				export npm_config_offline=false
				export npm_config_cache="${TMPDIR:-$HOME/.cache}/npm"
				env -u CLOUDFLARE_API_TOKEN -u YOUTUBE_CLIENT_ID -u YOUTUBE_CLIENT_SECRET -u YOUTUBE_REFRESH_TOKEN -u BASIN_SQL_TOKEN sh -ec "$1"
				env -u CLOUDFLARE_API_TOKEN -u YOUTUBE_CLIENT_ID -u YOUTUBE_CLIENT_SECRET -u YOUTUBE_REFRESH_TOKEN -u BASIN_SQL_TOKEN sh -ec "$2"
				exec sh -ec "$3"
				""",
			"youtube-control-deploy",
			_controlDeployParts[0],
			_controlDeployParts[1],
			_controlDeployParts[2],
		]
		env: _workerEnv & {
			CLOUDFLARE_API_TOKEN:  deploys.#Worker.CLOUDFLARE_API_TOKEN
			YOUTUBE_CLIENT_ID:     deploys.#Secret & {#folder: _controlSecretFolder, #name: "YOUTUBE_CLIENT_ID"}
			YOUTUBE_CLIENT_SECRET: deploys.#Secret & {#folder: _controlSecretFolder, #name: "YOUTUBE_CLIENT_SECRET"}
			YOUTUBE_REFRESH_TOKEN: deploys.#Secret & {#folder: _controlSecretFolder, #name: "YOUTUBE_REFRESH_TOKEN"}
			BASIN_SQL_TOKEN:       deploys.#Secret & {#folder: _controlSecretFolder, #name: "BASIN_SQL_TOKEN"}
		}
		inputs: [_controlDeployInputs]
	}

	"youtube-control-verify": schema.#Task & {
		description: "Trigger today's YouTube analytics sync/backfill Workflows and verify analytics lake rows"
		command:     "nix"
		args: [
			"shell",
			_nixpkgs + "#curl",
			_nixpkgs + "#jq",
			"-c",
			"sh",
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.academy/platform/youtube-control"
				export npm_config_offline=false
				export npm_config_cache="${TMPDIR:-$HOME/.cache}/npm"
				env -u CLOUDFLARE_API_TOKEN -u BASIN_SQL_TOKEN sh -ec "$1"
				exec sh -ec "$2"
				""",
			"youtube-control-verify",
			_controlVerifyParts[0],
			_controlVerifyParts[1],
		]
		env: _workerEnv & {
			CLOUDFLARE_API_TOKEN: deploys.#Worker.CLOUDFLARE_API_TOKEN
			BASIN_SQL_TOKEN:      deploys.#Secret & {#folder: _controlSecretFolder, #name: "BASIN_SQL_TOKEN"}
		}
		inputs: [_controlVerifyInputs]
	}

	"youtube-control-inspect": schema.#Task & {
		description: "Read-only Basin SQL inspection of likes storage in analytics.events_archive"
		command:     "nix"
		args: [
			"shell",
			_nixpkgs + "#curl",
			_nixpkgs + "#jq",
			"-c",
			"sh",
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.academy/platform/youtube-control"
				exec "$@"
				""",
			"youtube-control-inspect",
			_controlInspect.command,
			_controlInspect.args[0],
		]
		env: BASIN_SQL_TOKEN: deploys.#Secret & {#folder: _controlSecretFolder, #name: "BASIN_SQL_TOKEN"}
		inputs: [_controlInspectInputs]
	}

	"youtube-sync-deploy": schema.#Task & {
		description: "Install npm deps, test, migrate D1, ensure queues, and deploy rawkode-academy-youtube-sync"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.academy/platform/youtube-sync"
				export npm_config_offline=false
				export npm_config_cache="${TMPDIR:-$HOME/.cache}/npm"
				env -u CLOUDFLARE_API_TOKEN -u YOUTUBE_SYNC_CLIENT_ID -u YOUTUBE_SYNC_CLIENT_SECRET -u YOUTUBE_SYNC_REFRESH_TOKEN -u SYNC_ADMIN_TOKEN sh -ec "$1"
				env -u CLOUDFLARE_API_TOKEN -u YOUTUBE_SYNC_CLIENT_ID -u YOUTUBE_SYNC_CLIENT_SECRET -u YOUTUBE_SYNC_REFRESH_TOKEN -u SYNC_ADMIN_TOKEN sh -ec "$2"
				exec sh -ec "$3"
				""",
			"youtube-sync-deploy",
			_syncDeployParts[0],
			_syncDeployParts[1],
			_syncDeployApplyCmd,
		]
		env: _workerEnv & {
			CLOUDFLARE_API_TOKEN:       deploys.#Worker.CLOUDFLARE_API_TOKEN
			YOUTUBE_SYNC_CLIENT_ID:     deploys.#Secret & {#folder: _syncSecretFolder, #name: "YOUTUBE_SYNC_CLIENT_ID"}
			YOUTUBE_SYNC_CLIENT_SECRET: deploys.#Secret & {#folder: _syncSecretFolder, #name: "YOUTUBE_SYNC_CLIENT_SECRET"}
			YOUTUBE_SYNC_REFRESH_TOKEN: deploys.#Secret & {#folder: _syncSecretFolder, #name: "YOUTUBE_SYNC_REFRESH_TOKEN"}
			SYNC_ADMIN_TOKEN:           deploys.#Secret & {#folder: _syncSecretFolder, #name: "SYNC_ADMIN_TOKEN"}
		}
		inputs: [_syncDeployInputs]
	}

	"youtube-sync-plan": schema.#Task & {
		description: "Read live YouTube metadata, store a sync plan in D1, and print the diff report"
		command:     "nix"
		args: [
			"shell",
			_nixpkgs + "#curl",
			_nixpkgs + "#jq",
			"-c",
			"sh",
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.academy/platform/youtube-sync"
				exec "$@"
				""",
			"youtube-sync-plan",
			_syncPlan.command,
			_syncPlan.args[0],
			_syncPlan.args[1],
		]
		env: SYNC_ADMIN_TOKEN: deploys.#Secret & {#folder: _syncSecretFolder, #name: "SYNC_ADMIN_TOKEN"}
		inputs: [_syncOpsInputs]
	}

	"youtube-sync-apply": schema.#Task & {
		description: "Apply the YouTube metadata changes permitted by apply.json from the latest plan"
		command:     "nix"
		args: [
			"shell",
			_nixpkgs + "#curl",
			_nixpkgs + "#jq",
			"-c",
			"sh",
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.academy/platform/youtube-sync"
				exec "$@"
				""",
			"youtube-sync-apply",
			_syncApply.command,
			_syncApply.args[0],
			_syncApply.args[1],
		]
		env: SYNC_ADMIN_TOKEN: deploys.#Secret & {#folder: _syncSecretFolder, #name: "SYNC_ADMIN_TOKEN"}
		inputs: [_syncOpsInputs]
	}
}
