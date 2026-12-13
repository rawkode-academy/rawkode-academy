package cuenv

import "github.com/cuenv/cuenv/schema"

#AcademyProject

name:        "rawkode-academy-platform-transcriptions"
displayName: "Transcriptions"

let _t = tasks

// Run tasks non-hermetically so bun resolves on PATH in CI.
tasks: [string]: hermetic: false

env: {
	SERVICE_NAME: "transcriptions"
}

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
}

tasks: {
	deploy: schema.#Task & {
		command: "/bin/sh"
		args: ["-lc", "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c bun x wrangler deploy --config ./wrangler.jsonc"]
	}
	"check-missing": schema.#Task & {
		command: "bun"
		args: ["scripts/schedule_missing.ts"]
	}
	"schedule-missing": schema.#Task & {
		command: "bun"
		args: ["scripts/schedule_missing.ts", "--execute"]
	}
}
