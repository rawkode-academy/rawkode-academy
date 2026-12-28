package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/tools/check-inputs:check_inputs"
)

schema.#Project

name:        "rawkode-academy-platform-video-processing"
displayName: "Video Processing"

// Video processing: MP3 extraction and HLS transcoding, run by ffmpeg in
// Cloudflare Containers. Jobs arrive on a queue or by RPC from another Worker;
// one Durable Object per job owns its container. The container holds no
// credentials and has no network: the content bucket reaches it through a
// binding (src/gateway.ts). There are no secrets. Tasks run in this
// directory's flake.nix dev shell (Node), pinned by flake.lock, and Cloudflare
// access comes from the repository-wide token.

let _t = tasks

let _sources = ["src/**", "container/**", "scripts/**", "Dockerfile", "package.json", "package-lock.json", "tsconfig.json", "wrangler.jsonc", "flake.nix", "flake.lock"]
let _npm = "npm ci --no-audit --no-fund >/dev/null && "

ci: pipelines: {
	default: {
		environment: "production"
		when: {
			branch: ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t.deploy]
	}

	// Pull requests run the checks and tests and build the container image
	// (wrangler's dry run needs Docker); nothing is created or deployed.
	pullRequest: {
		when: pullRequest: true
		tasks: [_t.check, _t.test, _t.dryRun]
	}

	// Secretless Tartan check: flake check, typecheck, unit/ffmpeg tests, and
	// Worker bundle dry-run (--containers-rollout=none because the Tartan pilot
	// runner has no Docker daemon; container Dockerfile build stays on GitHub
	// until BuildKit parity is verified).
	check: {
		providers: ["tartan"]
		when: {
			branch:      ["main"]
			pullRequest: true
			manual:      true
			// Every task in full, every night: a push runs only what its files changed.
			scheduled: "27 1 * * *"
		}
		tasks: [_t.standalone]
	}
}

tasks: [string]: hermetic: false

tasks: {
	standalone: schema.#Task & {
		description: "Validate the flake, typecheck, test, and dry-run bundle the video-processing Worker"
		command:     "bash"
		args: ["-euo", "pipefail", "-c", """
			nix flake check --no-build --no-write-lock-file
			# The read-only offline cache in the runner is for Tartan's docs.
			# Use the public registry with the project's lockfile and a private cache.
			export npm_config_offline=false
			export npm_config_cache="${TMPDIR:-$HOME/.cache}/npm"
			export WRANGLER_SEND_METRICS=false
			npm ci --no-audit --no-fund >/dev/null
			npm run check
			npm test
			work=$(mktemp -d)
			trap 'rm -rf "$work"' EXIT
			npx --no-install wrangler deploy --dry-run --containers-rollout=none --outdir "$work/worker"
			test -n "$(find "$work/worker" -type f \\( -name '*.js' -o -name '*.mjs' \\) -size +0c -print -quit)"
			"""]
		inputs: [check_inputs.#Code, schema.#ModuleFiles & {
			paths: [
				"{projects/rawkode.academy/platform/env.cue,.github/workflows/rawkode-academy-platform-video-processing-pullrequest.yml}",
				"projects/rawkode.academy/env.cue",
				"env.cue", "projects/env.cue", "cue.mod/**", "cuenv.lock", "flakes/node/**",
				for path in check_inputs.#Install {path},
			]
		}]
	}

	check: schema.#Task & {
		command: "sh"
		args: ["-c", _npm + "npm run check"]
		inputs: _sources
	}

	test: schema.#Task & {
		command: "sh"
		args: ["-c", _npm + "npm test"]
		inputs: list.Concat([_sources, ["test/**"]])
	}

	dryRun: schema.#Task & {
		command: "sh"
		args: ["-c", _npm + "npm run types >/dev/null && npm run dry-run"]
		inputs: _sources
	}

	// Creates the queue and its dead-letter queue if they are missing, then
	// deploys the Worker, builds the image and rolls the containers out.
	deploy: schema.#Task & {
		command: "sh"
		args: ["-c", _npm + "npm run types >/dev/null && npm run check && npm test && npm run deploy"]
		inputs: list.Concat([_sources, ["env.cue", "test/**"]])
	}
}
