package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
)

schema.#Project

name:        "rawkode-dev"
displayName: "Rawkode Dev"
group:       "Sites"

// Tools (Bun, Node and workerd) come from flake.nix, locally and in CI.

let _t = tasks

// infrastructure.cue reads its state credentials from Infisical, so its plan
// and apply jobs log in.
_ciInfisicalInfrastructure: true

// wrangler.jsonc and wrangler.preview-migrations.jsonc are generated and
// gitignored, so they are listed by name: globs skip gitignored files.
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
	"ids.cue",
	"wrangler.cue",
	"flake.lock",
	"flake.nix",
	"package.json",
	"panda.config.ts",
	"patches/**",
	"postcss.config.cjs",
	"public/**",
	"scripts/**",
	"src/**",
	"tsconfig.json",
	"wrangler.jsonc",
]

// The pull request's number, read from the event that started the run.
// GITHUB_REF_NAME won't do: once a pull request closes it names the base
// branch, so the cleanup job would delete "pr-main".
let _previewName = #"pr-$(bun -e 'console.log(require(process.env.GITHUB_EVENT_PATH).pull_request.number)')"#

let _previewInputs = list.Concat([_buildInputs, [
	"env.cue",
	"ids.cue",
	"wrangler.cue",
	"wrangler.preview-migrations.jsonc",
]])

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

	// One Worker Preview per pull request from this repository's branches,
	// opened by its owners, members or collaborators. It deploys with the
	// production Workers token, like the website's previews; the bindings in
	// wrangler.jsonc's previews block keep it off the production PDS.
	pullRequest: {
		environment: "production"
		when: pullRequest: true
		provider: github: if: "github.event.pull_request.head.repo.full_name == github.repository && contains(fromJSON('[\"OWNER\",\"MEMBER\",\"COLLABORATOR\"]'), github.event.pull_request.author_association)"
		tasks: [_t.previews.deploy]
		annotations: "Preview URL": _t.previews.deploy.captures.previewUrl
	}

	previewCleanup: {
		environment: "production"
		when: pullRequest: types: ["closed"]
		tasks: [_t.previews.delete]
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

	// Cloudflare Worker Previews, one per pull request, on preview-only
	// resources. https://developers.cloudflare.com/workers/previews/
	previews: schema.#TaskGroup & {
		type: "group"

		migrate: schema.#Task & {
			description: "Apply Alteran D1 migrations to the shared preview database"
			hermetic:    false
			command:     "bun"
			args: ["x", "wrangler", "d1", "migrations", "apply", "ALTERAN_DB", "--remote", "--config", "wrangler.preview-migrations.jsonc"]
			inputs: _previewInputs
		}

		deploy: schema.#Task & {
			description: "Create or update the Worker Preview for this pull request"
			hermetic:    false
			env: GITHUB_EVENT_PATH: schema.#EnvPassthrough
			script: "bun x wrangler preview --name \"\(_previewName)\" --json"
			dependsOn: [_t.build, _t.previews.migrate]
			inputs: _previewInputs
			// `--json` reports `preview_urls` (or `preview.urls`).
			captures: previewUrl: pattern: #"(?:preview_)?urls"\s*:\s*\[\s*"(https://[^"]+)""#
		}

		delete: schema.#Task & {
			description: "Delete the Worker Preview for a closed pull request"
			hermetic:    false
			env: GITHUB_EVENT_PATH: schema.#EnvPassthrough
			script: "bun x wrangler preview delete --name \"\(_previewName)\" --skip-confirmation"
		}
	}
}
