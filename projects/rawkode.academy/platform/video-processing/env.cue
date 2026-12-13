package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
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
}

tasks: [string]: hermetic: false

tasks: {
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
