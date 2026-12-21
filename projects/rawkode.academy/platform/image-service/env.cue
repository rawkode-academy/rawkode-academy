package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

name:        "rawkode-academy-platform-image-service"
displayName: "Image Service"

let _t = tasks
let _previewWorkerName = "rawkode-academy-image-service-preview"
let _workersDevSubdomain = "rawkodeacademy"

ci: pipelines: {
	default: {
		environment: "production"
		when: {
			branch: ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t.test, _t.build, _t.deploy.main]
	}

	// Pull requests run without credentials: no previews or dry runs until a
	// trusted publisher deploys them.
	pullRequest: {
		when: {
			pullRequest: true
		}
		tasks: [_t.test, _t.build]
	}
}

// These tasks run in the checkout, not a hermetic execution root: they resolve
// dependencies from the workspace-hoisted node_modules, which is not declarable
// as task inputs. In an execution root `vitest` and `astro` are not found.
tasks: {
	dev: schema.#Task & {
		command: "bun"
		args: ["x", "wrangler", "dev"]
	}

	build: schema.#Task & {
		hermetic: false
		command: "sh"
		args: ["-c", "bun run build"]
		inputs: [
			"astro.config.ts",
			"package.json",
			"src/**",
			"tsconfig.json",
			"wrangler.jsonc",
		]
		outputs: ["dist/**"]
	}

	test: schema.#Task & {
		hermetic: false
		command: "sh"
		args: ["-c", "bun run test"]
		inputs: [
			"package.json",
			"src/**",
			"tsconfig.json",
			"vitest.config.ts",
		]
	}

	deploy: schema.#TaskGroup & {
		type: "group"
		main: schema.#Task & {
			hermetic: false
			command: "sh"
			args: ["-c", "bun x wrangler deploy --config ./dist/server/wrangler.json"]
			inputs: [
				"astro.config.ts",
				"package.json",
				"src/**",
				"wrangler.jsonc",
			]
		}
		preview: schema.#Task & {
			hermetic: false
			command: "sh"
			args: ["-c", "node -e 'const fs = require(\"fs\"); const config = JSON.parse(fs.readFileSync(\"./dist/server/wrangler.json\", \"utf8\")); config.name = \"\(_previewWorkerName)\"; config.workers_dev = true; delete config.routes; fs.writeFileSync(\"./dist/server/wrangler.preview.json\", JSON.stringify(config));' && bun x wrangler deploy --config ./dist/server/wrangler.preview.json && echo \"Version Preview URL: https://\(_previewWorkerName).\(_workersDevSubdomain).workers.dev\""]
			inputs: [
				"astro.config.ts",
				"package.json",
				"src/**",
				"wrangler.jsonc",
			]
			captures: previewUrl: {
				pattern: "Version Preview URL: (.+)"
			}
		}
	}
}
