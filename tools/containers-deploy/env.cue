package cuenv

import (
	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/infrastructure/deploys"
	video_processing "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/video-processing:cuenv"
)

schema.#Project

name:        "rawkode-academy-containers-deploy"
displayName: "Containers deploy"

// Production deploy pipelines on Tartan for Cloudflare Container Workers.
// Lives outside projects/rawkode.academy/ because projects/rawkode.academy/env.cue
// binds 1Password references in `environment: production`, which Tartan jobs
// cannot read; Tartan deploy tasks read Infisical with their own token instead
// (deploys.#Worker).
//
// Pipelines:
//  - `video-processing`: manual-only trial for
//    projects/rawkode.academy/platform/video-processing (`platform-video-processing`,
//    building the single-arch linux/amd64 image with rootless BuildKit, pushing
//    to registry.cloudflare.com, and deploying the Worker and both container
//    applications via a temporary JSON Wrangler config with @sha256: pinning).
//    Has zero branch or pullRequest triggers so merging introduces no automatic
//    deploy before the manual trial is verified.
//
// Rollback:
//  - Prior to cutover, re-run `.github/workflows/rawkode-academy-platform-video-processing-default.yml`
//    or roll back the Worker with `npx wrangler rollback` from
//    projects/rawkode.academy/platform/video-processing with
//    CLOUDFLARE_ACCOUNT_ID and CLOUDFLARE_API_TOKEN set.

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
		// Manual only for the trial: landing this configuration starts no deploy.
		when: manual: true
		tasks: [_t."video-processing"]
	}
}

tasks: [string]: hermetic: false

let _workerEnv = {
	WRANGLER_SEND_METRICS:                 "false"
	WRANGLER_LOAD_DOT_ENV:                 "false"
	CLOUDFLARE_LOAD_DEV_VARS_FROM_DOT_ENV: "false"
	CLOUDFLARE_CF_FETCH_ENABLED:           "false"
}

// Unify against video-processing's deploy task so command changes there fail `cue vet`.
let _videoProcessingDeploy = video_processing.tasks.deploy & {
	command: "sh"
	args:    ["-c", "npm ci --no-audit --no-fund >/dev/null && npm run types >/dev/null && npm run check && npm test && npm run deploy"]
}

let _videoProcessingInputs = schema.#ModuleFiles & {
	paths: [
		"cue.mod/module.cue",
		"env.cue",
		"flakes/node/**",
		"infrastructure/deploys/deploys.cue",
		"infrastructure/login-check/infisical-secret.sh",
		"tools/containers-deploy/deploy-container-worker.sh",
		"tools/containers-deploy/env.cue",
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
	]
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
}
