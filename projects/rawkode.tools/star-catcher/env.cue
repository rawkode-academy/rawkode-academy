package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/infrastructure/deploys"
)

schema.#Project

name:        "rawkode-tools-star-catcher"
displayName: "Star Catcher"

// Deployed by Tartan: the secrets come from Infisical, not 1Password.
_ownEnvironment:     true
_ownCloudflareToken: true
env: environment: production: deploys.#Worker

let _t = tasks

env: {
	SERVICE_NAME: "star-catcher"
}

ci: pipelines: {
	default: {
		providers: ["tartan"]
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
		command:  "sh"
		args: ["../../../infrastructure/deploys/in-workspace.sh", "bun", "x", "wrangler", "deploy"]
		// Without inputs, every push to main would deploy the Worker.
		inputs: [
			"env.cue",
			"package.json",
			"src/**",
			"tsconfig.json",
			"wrangler.jsonc",
			schema.#ModuleFiles & {paths: list.Concat([deploys.#WorkspaceFiles, [
				"packages/worker-telemetry/package.json",
				"packages/worker-telemetry/src/**",
				"packages/worker-telemetry/tsconfig.json",
			]])},
		]
	}
}
