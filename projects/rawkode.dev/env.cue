package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

name: "rawkode-dev"

// Tools (Bun, Node and workerd) come from flake.nix, locally and in CI.

let _t = tasks

// infrastructure.cue reads its state credentials from Infisical, so this
// project's jobs log in to it. A pull request job can't (the identities only
// trust main and the infrastructure-plan environment), so there is no
// pullRequest pipeline: pull requests get the infrastructure plan instead.
_ciInfisicalInfrastructure: true

let _buildInputs = [
	"astro.config.mjs",
	"package.json",
	"panda.config.ts",
	"postcss.config.cjs",
	"public/**",
	"scripts/generate-og.mjs",
	"src/**",
	"tsconfig.json",
	"wrangler.jsonc",
]

let _deployInputs = [
	"astro.config.mjs",
	"env.cue",
	"flake.lock",
	"flake.nix",
	"package.json",
	"panda.config.ts",
	"postcss.config.cjs",
	"public/**",
	"scripts/**",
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
		tasks: [_t.verify]
	}
}

tasks: {
	dev: schema.#Task & {
		description: "Start the Astro dev server"
		hermetic:    false
		command:     "bun"
		args: ["run", "dev"]
	}

	build: schema.#Task & {
		description: "Build the production site"
		hermetic:    false
		command:     "bun"
		args: ["run", "build"]
		inputs: _buildInputs
		outputs: ["dist/**"]
	}

	preview: schema.#Task & {
		description: "Preview the production build locally"
		hermetic:    false
		command:     "bun"
		args: ["run", "preview"]
		dependsOn: [_t.build]
	}

	// Alteran ships its migrations in the npm package. Wrangler records the
	// applied ones in d1_migrations, so only new ones run.
	migrate: schema.#Task & {
		description: "Apply Alteran D1 migrations to the production database"
		hermetic:    false
		command:     "bun"
		// Explicit --config: after a build, Wrangler would otherwise follow the
		// adapter's redirect to dist/server/wrangler.json.
		args: ["x", "wrangler", "d1", "migrations", "apply", "ALTERAN_DB", "--remote", "--config", "wrangler.jsonc"]
		inputs: ["package.json", "wrangler.jsonc"]
	}

	plan: schema.#Task & {
		description: "List pending production D1 migrations and dry-run the Worker upload, changing nothing"
		hermetic:    false
		command:     "sh"
		args: ["scripts/plan.sh"]
		dependsOn: [_t.build]
	}

	deploy: schema.#Task & {
		description: "Deploy to Cloudflare Workers"
		hermetic:    false
		command:     "bun"
		args: ["run", "deploy"]
		dependsOn: [_t.build, _t.migrate]
		inputs: _deployInputs
	}

	verify: schema.#Task & {
		description: "Check that production is healthy and publishes #atproto_kem"
		hermetic:    false
		command:     "bun"
		args: ["scripts/verify.ts"]
		dependsOn: [_t.deploy]
		// Same inputs as deploy: a task without inputs is always selected, and
		// its paths would make every push to main trigger a deploy.
		inputs: _deployInputs
	}
}
