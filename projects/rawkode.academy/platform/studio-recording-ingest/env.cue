package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

name:        "rawkode-academy-platform-studio-recording-ingest"
displayName: "Studio Recording Ingest"

let _t = tasks
let _taskPath = "/home/runner/.bun/bin:/Users/rawkode/.bun/bin:/run/current-system/sw/bin:/nix/var/nix/profiles/default/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"
let _queueName = "platform-studio-recording-ingest"
let _contentBucket = "rawkode-academy-content"

ci: pipelines: {
	// Main applies the D1 migrations and deploys, like every other service.
	// Recording ingest used to be rolled out by hand because Cloud Run
	// executions could be in flight; transcoding is now platform/video-processing,
	// which this Worker only calls through a service binding, and starting a
	// job twice is harmless (the recording's token is the job id).
	default: {
		environment: "production"
		when: {
			branch: ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t.check, _t.test, _t.deploy.main]
	}

	pullRequest: {
		when: {
			pullRequest: true
		}
		tasks: [_t.check, _t.test, _t.deploy."dry-run"]
	}
}

tasks: {
	check: schema.#Task & {
		hermetic: false
		command:  "sh"
		args: ["-lc", "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c bun run check"]
		env: PATH: _taskPath
		inputs: [
			schema.#ModuleFiles & {paths: ["bun.lock"]},
			"data-model/**",
			"package.json",
			"scripts/**",
			"src/**",
			"tests/**",
			"tsconfig.json",
			"wrangler.jsonc",
		]
	}

	test: schema.#Task & {
		hermetic: false
		command:  "sh"
		args: ["-lc", "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c bun run test"]
		env: PATH: _taskPath
		dependsOn: [_t.check]
		inputs: [
			schema.#ModuleFiles & {paths: ["bun.lock"]},
			"data-model/**",
			"package.json",
			"scripts/**",
			"src/**",
			"tests/**",
			"tsconfig.json",
		]
	}

	migrations: schema.#TaskGroup & {
		type: "group"
		remote: schema.#Task & {
			hermetic: false
			command:  "sh"
			args: ["-lc", "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c bun x wrangler d1 migrations apply \(_queueName) --remote"]
			env: PATH: _taskPath
			dependsOn: [_t.deploy."dry-run"]
			inputs: [
				schema.#ModuleFiles & {paths: ["bun.lock"]},
				"data-model/**",
				"package.json",
				"wrangler.jsonc",
			]
		}
	}

	deploy: schema.#TaskGroup & {
		type: "group"
		main: schema.#Task & {
			hermetic: false
			command:  "sh"
			args: ["-lc", "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c bun x wrangler deploy --config ./wrangler.jsonc"]
			env: PATH: _taskPath
			dependsOn: [_t.migrations.remote]
			inputs: [
				schema.#ModuleFiles & {paths: ["bun.lock"]},
				"data-model/**",
				"package.json",
				"src/**",
				"wrangler.jsonc",
			]
		}

		"dry-run": schema.#Task & {
			hermetic: false
			command:  "sh"
			args: ["-lc", "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c bun run deploy:dry-run"]
			env: PATH: _taskPath
			dependsOn: [_t.test]
			inputs: [
				schema.#ModuleFiles & {paths: ["bun.lock"]},
				"data-model/**",
				"package.json",
				"src/**",
				"wrangler.jsonc",
			]
		}
	}

	queues: schema.#TaskGroup & {
		type: "group"
		create: schema.#Task & {
			hermetic: false
			command:  "sh"
			args: ["-lc", "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c bun x wrangler queues create \(_queueName) && bun x wrangler queues create \(_queueName)-dlq"]
			env: PATH: _taskPath
		}
	}

	notify: schema.#TaskGroup & {
		type: "group"
		create: schema.#Task & {
			hermetic: false
			command:  "sh"
			args: ["-lc", "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c bun x wrangler r2 bucket notification create \(_contentBucket) --event-type object-create --queue \(_queueName) --prefix \"studio/recordings/\" --suffix \"/ready.json\""]
			env: PATH: _taskPath
		}

		list: schema.#Task & {
			hermetic: false
			command:  "sh"
			args: ["-lc", "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c bun x wrangler r2 bucket notification list \(_contentBucket)"]
			env: PATH: _taskPath
		}
	}
}
