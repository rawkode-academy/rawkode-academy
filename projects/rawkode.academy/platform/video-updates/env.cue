package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
)

schema.#Project

name:        "rawkode-academy-platform-video-updates"
displayName: "Video Updates"

// Updates a video and everything attached to it as a Cloudflare Workflow, then
// publishes an event the YouTube sync consumes. Tasks run in this directory's
// flake.nix dev shell (Bun and Node), pinned by flake.lock.

let _t = tasks

let _sources = ["src/**", "package.json", "wrangler.jsonc", "secrets.env", "flake.nix", "flake.lock", "tsconfig.json"]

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

	// Alert (scheduleIssues in tartan.cue), every three hours: a rollback that failed leaves two
	// databases disagreeing and is worth catching the same morning, and nothing here is urgent
	// within the hour. Quiet until the Worker is live.
	monitor: {
		providers:   ["tartan"]
		environment: "monitoring"
		when: {
			scheduled: "23 */3 * * *"
			manual:    true
		}
		tasks: [_t.monitor]
	}

	// Pull requests run without credentials: tests only.
	pullRequest: {
		when: pullRequest: true
		tasks: [_t.check, _t.test]
	}
}

tasks: [string]: hermetic: false

tasks: {
	monitor: schema.#Task & {
		description: "Fail when a video update failed, got stuck or never published its event"
		command:     "bun"
		args: ["scripts/monitor.ts"]
		inputs: ["scripts/monitor.ts"]
		// Temporary: proves that a failing scheduled run opens a Tartan issue. Removed by the next commit.
		env: MONITOR_FORCE_PROBLEM: "scheduleIssues proof, 28 December 2026"
	}

	check: schema.#Task & {
		command: "bun"
		args: ["run", "check"]
		inputs: _sources
	}

	test: schema.#Task & {
		command: "bun"
		args: ["run", "test"]
		inputs: list.Concat([_sources, ["test/**"]])
	}

	// CI on main: tests, creates the queues if missing (the YouTube sync consumes
	// them, so its deploy creates them too), then deploys the Worker with the
	// website's cache invalidation token. The secret goes in a JSON file, as the
	// website's deploy does: a .env file would cut a token at a "#" or expand a "$".
	deploy: schema.#Task & {
		command: "sh"
		args: ["-c", "bun run check && bun run test && for q in platform-video-updated platform-video-updated-dlq; do bun x wrangler queues info $q >/dev/null 2>&1 || bun x wrangler queues create $q; done && d=$(mktemp -d) && trap 'rm -rf \"$d\"' EXIT && bun -e 'const t = process.env.CACHE_INVALIDATION_TOKEN; if (!t) throw new Error(\"CACHE_INVALIDATION_TOKEN is not set\"); await Bun.write(process.argv[1], JSON.stringify({ CACHE_INVALIDATION_TOKEN: t }))' \"$d/secrets.json\" && bun x wrangler deploy --secrets-file \"$d/secrets.json\""]
		inputs: list.Concat([_sources, ["env.cue", "test/**"]])
		env: CACHE_INVALIDATION_TOKEN: schema.#OnePasswordRef & {
			ref: "op://sa.rawkode.academy/website-cache-invalidation/password"
		}
	}
}
