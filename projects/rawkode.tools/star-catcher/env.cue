package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

name:        "rawkode-tools-star-catcher"
displayName: "Star Catcher"

let _t = tasks

env: {
	SERVICE_NAME: "star-catcher"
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
	cloudflare: schema.#TaskGroup & {
		type: "group"
		types: schema.#Task & {
			hermetic: false
			command:  "bun"
			args: ["x", "wrangler", "types"]
			inputs: ["wrangler.jsonc"]
			outputs: ["worker-configuration.d.ts"]
		}
	}

	dev: schema.#Task & {
		hermetic: false
		command:  "bun"
		args: ["x", "wrangler", "dev"]
		dependsOn: [_t.cloudflare.types]
	}

	deploy: schema.#Task & {
		hermetic: false
		command:  "bun"
		args: ["x", "wrangler", "deploy"]
		dependsOn: [_t.cloudflare.types]
	}
}
