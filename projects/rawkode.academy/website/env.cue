package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

name:        "rawkode-academy-website"
displayName: "Website"

// Only tasks.deploy.main (retained for CUE command unification with
// tools/website-deploy/env.cue; no longer wired into a GitHub CI pipeline)
// declares Infisical secrets. deploy.preview uses Cloudflare Turnstile test
// keys and never reads Infisical.
_ciInfisicalOidc: true

let _t = tasks

// CI tasks resolve their tools through Nix directly, the way the platform
// services do, instead of relying on the Nix dev shell being materialised on
// the runner. The explicit PATH exposes the runner's Nix profile and Bun.
let _taskPath = "/home/runner/.bun/bin:/Users/rawkode/.bun/bin:/run/current-system/sw/bin:/nix/var/nix/profiles/default/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"
let _toolchain = "nix shell nixpkgs#bun nixpkgs#nodejs_24 nixpkgs#d2 -c"
env: {
	GRAPHQL_ENDPOINT: "https://api.rawkode.academy/"
	// Bypass the game login gate in local dev only. Production MUST require
	// login (games read Astro.locals.user); the production override forces it off.
	DISABLE_GAME_AUTH: true
	environment: production: {
		DISABLE_GAME_AUTH: false
		// Worker secret for POST /api/cache/invalidate; scripts/wrangler-deploy.ts
		// uploads it with every deploy and preview.
		CACHE_INVALIDATION_TOKEN: schema.#OnePasswordRef & {
			ref: "op://sa.rawkode.academy/website-cache-invalidation/password"
		}
	}
}

ci: pipelines: {
	pullRequest: {
		environment: "production"
		when: {
			pullRequest: true
		}
		tasks: [_t.deploy.preview]
		annotations: "Preview URL": _t.deploy.preview.captures.previewUrl
	}
}

tasks: {
	dev: schema.#Task & {
		hermetic: false
		command:  "bun"
		args:     ["run", "dev"]

		inputs: [
			"astro.config.mts",
			"package.json",
			schema.#ModuleFiles & {paths: ["bun.lock"]},
			schema.#ModuleFiles & {paths: ["packages/live-viewer/**"]},
			"scripts/**",
			"vitest.config.ts",
			"public/**",
			"src/**",
		]
	}

	build: schema.#Task & {
		hermetic: false
		command:  "sh"
		args:     ["-lc", "\(_toolchain) bun run build"]
		env: PATH: _taskPath

		// env.cue is included so build-time env changes (e.g. DISABLE_GAME_AUTH)
		// mark the build/deploy affected; otherwise CI would skip the redeploy.
		inputs: [
			// Articles and series are files compiled into the site; all other
			// content is served live from the API gateway.
			schema.#ModuleFiles & {paths: ["content/articles/**"]},
			schema.#ModuleFiles & {paths: ["content/series/**"]},
			"astro.config.mts",
			"env.cue",
			schema.#ModuleFiles & {paths: ["packages/design-system/**"]},
			schema.#ModuleFiles & {paths: ["packages/guest-scope/**"]},
			schema.#ModuleFiles & {paths: ["packages/rich-text/**"]},
			"package.json",
			schema.#ModuleFiles & {paths: ["bun.lock"]},
			schema.#ModuleFiles & {paths: ["packages/live-viewer/**"]},
			schema.#ModuleFiles & {paths: ["projects/rawkode.academy/games/secrets-of-kubernetes/constants/**"]},
			"scripts/**",
			"tsconfig.json",
			"vitest.config.ts",
			"worker-configuration.d.ts",
			"public/**",
			"src/**",
			"wrangler.jsonc",
		]

		outputs: [
			"dist/**",
		]
	}

	deploy: schema.#TaskGroup & {
		type: "group"
		main: schema.#Task & {
			hermetic: false
			command:  "sh"
			args: [
				"-lc",
				"\(_toolchain) sh -c 'bun run build && bun scripts/wrangler-deploy.ts deploy --config ./dist/server/wrangler.json --purge'",
			]
			labels: ["infisical"]
			env: {
				PATH: _taskPath
				// Written to Infisical by the observability collector's
				// infrastructure.cue. scripts/wrangler-deploy.ts uploads it.
				BASIN_SQL_TOKEN: schema.#InfisicalSecret & {
					projectId:   "6575a392d7a5ef0555ade86b"
					environment: "production"
					secretPath:  "/projects/rawkode-academy/website"
					secretName:  "BASIN_SQL_TOKEN"
					apiUrl:      "https://app.infisical.com"
				}
				// Written to Infisical by infrastructure/website-turnstile. The
				// partnership enquiry form refuses every enquiry without them.
				TURNSTILE_SITE_KEY: schema.#InfisicalSecret & {
					projectId:   "6575a392d7a5ef0555ade86b"
					environment: "production"
					secretPath:  "/projects/rawkode-academy/website"
					secretName:  "TURNSTILE_SITE_KEY"
					apiUrl:      "https://app.infisical.com"
				}
				TURNSTILE_SECRET_KEY: schema.#InfisicalSecret & {
					projectId:   "6575a392d7a5ef0555ade86b"
					environment: "production"
					secretPath:  "/projects/rawkode-academy/website"
					secretName:  "TURNSTILE_SECRET_KEY"
					apiUrl:      "https://app.infisical.com"
				}
			}
			// env.cue drives build-time vars (e.g. DISABLE_GAME_AUTH); include it so
			// an env-only change marks this deploy affected (else CI skips it).
			inputs: [
				// Articles and series are files compiled into the site; all other
				// content is served live from the API gateway.
				schema.#ModuleFiles & {paths: ["content/articles/**"]},
				schema.#ModuleFiles & {paths: ["content/series/**"]},
				"astro.config.mts",
				"env.cue",
				schema.#ModuleFiles & {paths: ["packages/design-system/**"]},
				schema.#ModuleFiles & {paths: ["packages/guest-scope/**"]},
				schema.#ModuleFiles & {paths: ["packages/rich-text/**"]},
				"package.json",
				schema.#ModuleFiles & {paths: ["bun.lock"]},
				schema.#ModuleFiles & {paths: ["packages/live-viewer/**"]},
				schema.#ModuleFiles & {paths: ["projects/rawkode.academy/games/secrets-of-kubernetes/constants/**"]},
				"scripts/**",
				"tsconfig.json",
				"vitest.config.ts",
				"worker-configuration.d.ts",
				"public/**",
				"src/**",
				"wrangler.jsonc",
			]
		}
		preview: schema.#Task & {
			hermetic: false
			command:  "sh"
			args:     ["-lc", "\(_toolchain) bun scripts/wrangler-deploy.ts versions upload"]
			env: {
				PATH: _taskPath
				// Pull request jobs never read Infisical (only main can), so a
				// preview carries Cloudflare's published always-pass Turnstile
				// test keys. They verify the form's plumbing; the real keys are
				// checked on the production deploy.
				TURNSTILE_SITE_KEY:   "1x00000000000000000000AA"
				TURNSTILE_SECRET_KEY: "1x0000000000000000000000000000000AA"
			}
			dependsOn: [_t.build]
			// A pull-request preview is the pipeline's deliverable, so it must run
			// whenever this pipeline is invoked. The build remains its dependency.
			captures: previewUrl: {
				pattern: "Version Preview URL: (.+)"
			}
		}
	}
}
