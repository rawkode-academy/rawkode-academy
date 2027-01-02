package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/infrastructure/deploys"
	collab "github.com/rawkode-academy/rawkode-academy/projects/collab.rawkode.academy:cuenv"
	video_processing "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/video-processing:cuenv"
)

schema.#Project

name:        "rawkode-academy-containers-deploy"
displayName: "Containers deploy"

// Production deploy pipelines on Tartan for Cloudflare Container Workers.
// Lives outside projects/rawkode.academy/ because projects/rawkode.academy/env.cue
// binds 1Password references in `environment: production`, which Tartan jobs
// cannot read; Tartan deploy tasks read Infisical with their own token instead
// (deploys.#Worker and deploys.#Secret).
//
// Pipelines:
//  - `video-processing`: runs on pushes to `main` and manual dispatch in
//    `production` for projects/rawkode.academy/platform/video-processing
//    (`platform-video-processing`, building the single-arch linux/amd64 image
//    with rootless BuildKit, pushing to registry.cloudflare.com, and deploying
//    the Worker and both container applications via a temporary JSON Wrangler
//    config with @sha256: pinning).
//  - `collab`: manual-only trial (`when: manual: true`, zero branch or
//    pullRequest triggers) for projects/collab.rawkode.academy: checks, tests,
//    builds, and deploys the Astro portal Worker (`rawkode-academy-collab`),
//    provisions fingerprinter queues and R2 notification, and deploys the
//    container Worker (`rawkode-academy-collab-fingerprinter`, container app
//    `rawkode-academy-collab-fingerprinter-fingerprinter`) with the four
//    DRAFTS_* secrets from Infisical `/projects/collab-rawkode-academy`.
//
// Rollback:
//  - `video-processing`: re-run
//    `.github/workflows/rawkode-academy-platform-video-processing-default.yml`
//    while it remains active, or roll back the Worker with
//    `npx wrangler rollback` from
//    projects/rawkode.academy/platform/video-processing with
//    CLOUDFLARE_ACCOUNT_ID and CLOUDFLARE_API_TOKEN set.
//  - `collab`: prior to cutover, re-run
//    `.github/workflows/rawkode-academy-collab-default.yml`, or roll back
//    either Worker (`rawkode-academy-collab` or
//    `rawkode-academy-collab-fingerprinter`) with `npx wrangler rollback` from
//    projects/collab.rawkode.academy with CLOUDFLARE_ACCOUNT_ID and
//    CLOUDFLARE_API_TOKEN set.

let _t = tasks

// Deployed by Tartan: credentials come from Infisical, not 1Password.
_ownEnvironment:     true
_ownCloudflareToken: true

env: {
	CLOUDFLARE_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce"
	environment: production: deploys.#Worker
}

ci: pipelines: {
	"video-processing": {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t."video-processing"]
	}
	collab: {
		providers:   ["tartan"]
		environment: "production"
		// Manual only for the trial: landing this configuration starts no deploy.
		when: manual: true
		tasks: [_t.collab]
	}
}

tasks: [string]: hermetic: false

let _workerEnv = {
	WRANGLER_SEND_METRICS:                 "false"
	WRANGLER_LOAD_DOT_ENV:                 "false"
	CLOUDFLARE_LOAD_DEV_VARS_FROM_DOT_ENV: "false"
	CLOUDFLARE_CF_FETCH_ENABLED:           "false"
}

let _collabSecretFolder = "/projects/collab-rawkode-academy"

// Unify against video-processing's deploy task so command changes there fail `cue vet`.
let _videoProcessingDeploy = video_processing.tasks.deploy & {
	command: "sh"
	args:    ["-c", "npm ci --no-audit --no-fund >/dev/null && npm run types >/dev/null && npm run check && npm test && npm run deploy"]
}

// Unify against collab's deploy tasks so command changes there fail `cue vet`.
let _collabDeploy = collab.tasks.deploy & {
	command: "sh"
	args:    ["-c", "npm ci --workspaces=false --no-audit --no-fund >/dev/null && npm run design-system --workspaces=false >/dev/null && npm run check --workspaces=false && npm test --workspaces=false && npm run build --workspaces=false && npx --no-install wrangler deploy --secrets-file secrets.env"]
}
let _collabFingerprinterDeploy = collab.tasks.fingerprinterDeploy & {
	command: "sh"
	args:    ["-c", "npm ci --workspaces=false --no-audit --no-fund >/dev/null && npm run design-system --workspaces=false >/dev/null && npm test --workspaces=false && npm run fingerprinter:deploy --workspaces=false"]
}

let _commonInputs = [
	"cue.mod/module.cue",
	"env.cue",
	"flakes/node/**",
	"infrastructure/deploys/deploys.cue",
	"infrastructure/login-check/infisical-secret.sh",
	"tools/containers-deploy/deploy-container-worker.sh",
	"tools/containers-deploy/env.cue",
]

let _videoProcessingInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/platform/video-processing/Dockerfile",
		"projects/rawkode.academy/platform/video-processing/container/**",
		"projects/rawkode.academy/platform/video-processing/env.cue",
		"projects/rawkode.academy/platform/video-processing/flake.lock",
		"projects/rawkode.academy/platform/video-processing/flake.nix",
		"projects/rawkode.academy/platform/video-processing/package-lock.json",
		"projects/rawkode.academy/platform/video-processing/package.json",
		"projects/rawkode.academy/platform/video-processing/scripts/**",
		"projects/rawkode.academy/platform/video-processing/src/**",
		"projects/rawkode.academy/platform/video-processing/test/**",
		"projects/rawkode.academy/platform/video-processing/tsconfig.json",
		"projects/rawkode.academy/platform/video-processing/wrangler.jsonc",
	]])
}

let _collabInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"packages/design-system/**",
		"projects/collab.rawkode.academy/astro.config.mjs",
		"projects/collab.rawkode.academy/env.cue",
		"projects/collab.rawkode.academy/fingerprinter/**",
		"projects/collab.rawkode.academy/flake.lock",
		"projects/collab.rawkode.academy/flake.nix",
		"projects/collab.rawkode.academy/package-lock.json",
		"projects/collab.rawkode.academy/package.json",
		"projects/collab.rawkode.academy/secrets.env",
		"projects/collab.rawkode.academy/src/**",
		"projects/collab.rawkode.academy/test/**",
		"projects/collab.rawkode.academy/tsconfig.json",
		"projects/collab.rawkode.academy/wrangler.jsonc",
	]])
}

tasks: {
	"video-processing": schema.#Task & {
		description: "Check, test, build/push via rootless BuildKit, and deploy platform-video-processing on Cloudflare Workers"
		command:     "bash"
		args: [
			"-euo",
			"pipefail",
			"-c",
			"""
				root=$(git rev-parse --show-toplevel)
				proj="$root/projects/rawkode.academy/platform/video-processing"
				# Capture bun from the root flake devShell before entering video-processing's Node/ffmpeg shell.
				bun_bin="$(command -v bun)"
				# The read-only offline cache in the runner is for Tartan's docs.
				# Use the public registry with the project's lockfile and a private cache.
				export npm_config_offline=false
				export npm_config_cache="${TMPDIR:-$HOME/.cache}/npm"
				# Run install, typecheck, and ffmpeg tests without Cloudflare credentials.
				env -u CLOUDFLARE_API_TOKEN nix develop --no-write-lock-file "$proj" --command sh -ec '
					cd "$1"
					npm ci --no-audit --no-fund >/dev/null
					npm run types >/dev/null
					npm run check
					npm test
				' video-processing-check "$proj"
				nix develop --no-write-lock-file "$proj" --command sh -ec '
					cd "$1"
					sh scripts/provision.sh
				' video-processing-provision "$proj"
				exec nix develop --no-write-lock-file "$proj" --command env BUN_BIN="$bun_bin" bash "$root/tools/containers-deploy/deploy-container-worker.sh" \
					--project-dir "$proj" \
					--config "wrangler.jsonc" \
					--context "." \
					--dockerfile "." \
					--repo "platform-video-processing"
				""",
			_videoProcessingDeploy.args[1],
		]
		env:    _workerEnv
		inputs: [_videoProcessingInputs]
	}

	collab: schema.#Task & {
		description: "Check, test, build, and deploy rawkode-academy-collab and its fingerprinter Container Worker on Cloudflare Workers"
		command:     "bash"
		args: [
			"-euo",
			"pipefail",
			"-c",
			"""
				root=$(git rev-parse --show-toplevel)
				proj="$root/projects/collab.rawkode.academy"
				# Capture bun from the root flake devShell before entering collab's Node shell.
				bun_bin="$(command -v bun)"
				# The read-only offline cache in the runner is for Tartan's docs.
				# Use the public registry with the project's lockfile and a private cache.
				export npm_config_offline=false
				export npm_config_cache="${TMPDIR:-$HOME/.cache}/npm"
				# Run install, design-system build, typecheck, tests, and Astro build without Cloudflare or R2 draft credentials.
				env \
					-u CLOUDFLARE_API_TOKEN \
					-u DRAFTS_READ_ACCESS_KEY_ID \
					-u DRAFTS_READ_SECRET_ACCESS_KEY \
					-u DRAFTS_WRITE_ACCESS_KEY_ID \
					-u DRAFTS_WRITE_SECRET_ACCESS_KEY \
					nix develop --no-write-lock-file "$proj" --command sh -ec '
						cd "$1"
						npm ci --workspaces=false --no-audit --no-fund >/dev/null
						npm run design-system --workspaces=false >/dev/null
						npm run check --workspaces=false
						npm test --workspaces=false
						npm run build --workspaces=false
					' collab-build "$proj"
				# Deploy the main Astro portal Worker with DRAFTS_* Worker secrets.
				nix develop --no-write-lock-file "$proj" --command sh -ec '
					cd "$1"
					npx --no-install wrangler deploy --secrets-file secrets.env
				' collab-portal-deploy "$proj"
				# Provision fingerprinter queues and R2 notification without R2 draft credentials.
				env \
					-u DRAFTS_READ_ACCESS_KEY_ID \
					-u DRAFTS_READ_SECRET_ACCESS_KEY \
					-u DRAFTS_WRITE_ACCESS_KEY_ID \
					-u DRAFTS_WRITE_SECRET_ACCESS_KEY \
					nix develop --no-write-lock-file "$proj" --command sh -ec '
						cd "$1"
						sh fingerprinter/provision.sh
					' collab-fingerprinter-provision "$proj"
				exec nix develop --no-write-lock-file "$proj" --command env BUN_BIN="$bun_bin" bash "$root/tools/containers-deploy/deploy-container-worker.sh" \
					--project-dir "$proj" \
					--config "fingerprinter/wrangler.jsonc" \
					--context "." \
					--dockerfile "fingerprinter" \
					--repo "rawkode-academy-collab-fingerprinter" \
					--secrets-file "secrets.env"
				""",
			_collabDeploy.args[1],
			_collabFingerprinterDeploy.args[1],
		]
		env: _workerEnv & {
			ASTRO_TELEMETRY_DISABLED:       "1"
			DRAFTS_READ_ACCESS_KEY_ID:      deploys.#Secret & {#folder: _collabSecretFolder, #name: "DRAFTS_READ_ACCESS_KEY_ID"}
			DRAFTS_READ_SECRET_ACCESS_KEY:  deploys.#Secret & {#folder: _collabSecretFolder, #name: "DRAFTS_READ_SECRET_ACCESS_KEY"}
			DRAFTS_WRITE_ACCESS_KEY_ID:     deploys.#Secret & {#folder: _collabSecretFolder, #name: "DRAFTS_WRITE_ACCESS_KEY_ID"}
			DRAFTS_WRITE_SECRET_ACCESS_KEY: deploys.#Secret & {#folder: _collabSecretFolder, #name: "DRAFTS_WRITE_SECRET_ACCESS_KEY"}
		}
		inputs: [_collabInputs]
	}
}
