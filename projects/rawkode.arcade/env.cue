package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/tools/check-inputs:check_inputs"
)

schema.#Project

name:        "rawkode-arcade"
displayName: "Rawkode Arcade"
group:       "Sites"

let _t = tasks

ci: pipelines: {
	check: {
		providers: ["tartan"]
		when: {
			branch: ["main"]
			pullRequest: true
			manual:      true
			// Every task in full, every night: a push runs only what its files changed.
			scheduled: "7 2 * * *"
		}
		tasks:     [_t.validateLinux]
	}
	default: {
		when: {branch: ["main"], defaultBranch: true, manual: true}
		// Hold deployment until the Studio and viewer rollout is coordinated.
		tasks: [_t.validate]
	}
	pullRequest: {
		environment: "development"
		when: {pullRequest: true}
		tasks: [_t.validate]
	}
}

env: {
	TICKET_SECRET:  "local-development-secret-change-me"
	SESSION_SECRET: "local-development-secret-change-me"
	ENVIRONMENT:    "development"

	environment: production: {
		TICKET_SECRET: schema.#OnePasswordRef & {ref: "op://sa.rawkode.academy/arcade/ticket-secret"}
		SESSION_SECRET: schema.#OnePasswordRef & {ref: "op://sa.rawkode.academy/arcade/session-secret"}
	}
}

tasks: {
	validateLinux: schema.#Task & {
		description: "Validate Arcade and exercise the built site with locked Chromium on Linux"
		hermetic:    false
		command:     "bash"
		env: {
			CI:                       "true"
			ASTRO_TELEMETRY_DISABLED: "1"
			WRANGLER_SEND_METRICS:    "false"
		}
		args: ["-euo", "pipefail", "-c", """
			cd "$(git rev-parse --show-toplevel)"
			cuenv sync codegen -A >/dev/null
			bun install --frozen-lockfile --ignore-scripts --filter=rawkodeacademy --filter=./packages/live-viewer --filter=./projects/rawkode.arcade
			cd projects/rawkode.arcade
			bun run validate:build
			# Playwright's --with-deps tries to modify the host as root.
			browsers="$(nix build --no-write-lock-file --no-link --print-out-paths .#ci-browsers)"
			test -r "$browsers/fonts.conf"
			export PLAYWRIGHT_BROWSERS_PATH="$browsers" FONTCONFIG_FILE="$browsers/fonts.conf"
			bun run test:e2e
			"""]
		inputs: list.Concat([_t.validate.inputs, [
			"ci-browsers.nix",
			schema.#ModuleFiles & {
				paths: [
					for path in check_inputs.#EveryProject {path},
					"projects/env.cue", "cue.mod/**", "cuenv.lock",
					for path in check_inputs.#Install {path},
					"flakes/bun/**", "flakes/node/**",
					// Every module glob must match. The root config survives workflow removal.
					"{env.cue,.github/workflows/rawkode-arcade-default.yml,.github/workflows/rawkode-arcade-pullrequest.yml}",
				]
			},
		]])
	}
	check: schema.#Task & {
		hermetic: false
		command:  "bun"
		args: ["run", "check"]
		// panda.config.ts and astro.config.mts are load-bearing for `check`:
		// it runs panda codegen and the design-token guard, which reads the
		// token values straight out of the config.
		inputs: ["src/**", "scripts/**", "tsconfig.json", "panda.config.ts", "astro.config.mts", "wrangler.jsonc", "env.cue", "package.json", "flake.nix", "flake.lock", schema.#ModuleFiles & {paths: ["bun.lock"]}, schema.#ModuleFiles & {paths: ["packages/live-viewer/**"]}]
		outputs: ["styled-system/**", ".astro/**"]
	}
	test: schema.#Task & {
		hermetic: false
		command:  "bun"
		args: ["run", "test"]
		inputs: ["src/**", "tests/**", "scripts/**", "migrations/**", "vitest.config.ts", "wrangler.test.jsonc", "panda.config.ts", "package.json", schema.#ModuleFiles & {paths: ["bun.lock"]}, schema.#ModuleFiles & {paths: ["packages/live-viewer/**"]}]
	}
	e2e: schema.#Task & {
		hermetic: false
		command:  "sh"
		args: ["-lc", "bun x playwright install --with-deps chromium && bun run test:e2e"]
		// Task environments are explicit: do not rely on the runner's CI variable
		// surviving cuenv's environment filtering.
		env: CI: "true"
		dependsOn: [_t.build]
		inputs: ["src/**", "e2e/**", "scripts/**", "dist/**", "wrangler.jsonc", "package.json", schema.#ModuleFiles & {paths: ["bun.lock"]}, schema.#ModuleFiles & {paths: ["packages/live-viewer/**"]}]
	}
	dev: schema.#Task & {
		hermetic: false
		command:  "bun"
		args: ["run", "dev"]
	}
	build: schema.#Task & {
		hermetic: false
		command:  "bun"
		args: ["run", "build"]
		inputs: ["src/**", "scripts/**", "public/**", "astro.config.mts", "panda.config.ts", "tsconfig.json", "wrangler.jsonc", "env.cue", "package.json", "flake.nix", "flake.lock", schema.#ModuleFiles & {paths: ["bun.lock"]}, schema.#ModuleFiles & {paths: ["packages/live-viewer/**"]}]
		outputs: ["dist/**", ".wrangler/deploy/config.json"]
	}
	validate: schema.#Task & {
		hermetic: false
		command:  "bun"
		args: ["run", "validate"]
		env: CI: "true"
		// Keep workerd users sequential and build exactly once. A single task
		// also avoids deeply expanded CUE task references during evaluation.
		inputs: ["src/**", "tests/**", "e2e/**", "scripts/**", "public/**", "migrations/**", "astro.config.mts", "panda.config.ts", "postcss.config.cjs", "tsconfig.json", "vitest.config.ts", "wrangler.jsonc", "wrangler.test.jsonc", "env.cue", "package.json", "flake.nix", "flake.lock", schema.#ModuleFiles & {paths: ["bun.lock"]}, schema.#ModuleFiles & {paths: ["packages/live-viewer/\(check_inputs.#Code)"]}]
		outputs: ["dist/**", "styled-system/**", ".astro/**", ".wrangler/deploy/config.json"]
	}
	migrate: schema.#TaskGroup & {
		type: "group"
		remote: schema.#Task & {
			hermetic: false
			command:  "bun"
			args: ["run", "db:migrate:remote"]
			dependsOn: [_t.build]
			inputs: ["migrations/**", "wrangler.jsonc", "package.json", schema.#ModuleFiles & {paths: ["bun.lock"]}]
		}
	}
	deploy: schema.#TaskGroup & {
		type: "group"
		main: schema.#Task & {
			hermetic: false
			command:  "bun"
			// Deploy the exact artifact that passed browser validation.
			args: ["run", "deploy:built"]
			dependsOn: [_t.validate]
			inputs: ["src/**", "tests/**", "e2e/**", "scripts/**", "migrations/**", "astro.config.mts", "panda.config.ts", "wrangler.jsonc", "package.json", schema.#ModuleFiles & {paths: ["bun.lock"]}, schema.#ModuleFiles & {paths: ["packages/live-viewer/**"]}]
		}
		preview: schema.#Task & {
			hermetic: false
			command:  "bun"
			args: ["run", "deploy:preview:built"]
			dependsOn: [_t.validate]
			inputs: ["src/**", "tests/**", "e2e/**", "scripts/**", "migrations/**", "astro.config.mts", "panda.config.ts", "wrangler.jsonc", "package.json", schema.#ModuleFiles & {paths: ["bun.lock"]}, schema.#ModuleFiles & {paths: ["packages/live-viewer/**"]}]
		}
	}
}
