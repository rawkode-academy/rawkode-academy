package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
)

schema.#Project

name:        "rawkode-academy-platform-collaboration-publisher"
displayName: "Collaboration Publisher"

// Publishes approved review cuts: a cron starts a Cloudflare Workflow for each
// publication collaboration-reviews queues, which copies the cut out of the
// private drafts bucket, hands it to studio-recording-ingest for HLS and asks
// youtube-sync to upload it Unlisted. No secrets: everything is a binding.
// Cloudflare access comes from the repository-wide token.

let _t = tasks
let _taskPath = "/home/runner/.bun/bin:/Users/rawkode/.bun/bin:/run/current-system/sw/bin:/nix/var/nix/profiles/default/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"
let _bun = "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c "

// The ingest's ready-marker contract and collaboration-reviews' migrations are
// part of what this Worker is tested and built against.
let _sources = [
	schema.#ModuleFiles & {paths: ["bun.lock"]},
	schema.#ModuleFiles & {paths: ["projects/rawkode.academy/platform/studio-recording-ingest/src/contracts.ts"]},
	schema.#ModuleFiles & {paths: ["projects/rawkode.academy/platform/collaboration-reviews/data-model/migrations/**"]},
	"package.json",
	"src/**",
	"tsconfig.json",
	"wrangler.jsonc",
]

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

	pullRequest: {
		when: pullRequest: true
		tasks: [_t.test]
	}
}

tasks: [string]: hermetic: false

tasks: {
	check: schema.#Task & {
		command: "sh"
		args: ["-lc", _bun + "bun run check"]
		env: PATH: _taskPath
		inputs: list.Concat([_sources, ["tests/**"]])
	}

	test: schema.#Task & {
		command: "sh"
		args: ["-lc", _bun + "bun run test"]
		env: PATH: _taskPath
		dependsOn: [_t.check]
		inputs: list.Concat([_sources, ["tests/**"]])
	}

	// The first deploy creates the collaboration-review-publish Workflow.
	deploy: schema.#Task & {
		command: "sh"
		args: ["-lc", _bun + "bun run test && " + _bun + "bun x wrangler deploy"]
		env: PATH: _taskPath
		dependsOn: [_t.check]
		inputs: list.Concat([_sources, ["env.cue", "tests/**"]])
	}
}
