package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/infrastructure/deploys"
)

schema.#Project

name:        "rawkode-tools-telemetry-collector"
displayName: "Telemetry Collector"

// Tools (Bun, Node, curl, and Python with PyIceberg for basin/) come from
// flake.nix, locally and in CI.

let _t = tasks

let _deployInputs = [
	"env.cue",
	"flake.lock",
	"flake.nix",
	"package.json",
	"scripts/wrangler-deploy.ts",
	"src/**",
	"tsconfig.json",
	"wrangler.jsonc",
	schema.#ModuleFiles & {
		paths: list.Concat([deploys.#WorkspaceFiles, [
			"packages/worker-telemetry/package.json",
			"packages/worker-telemetry/src/**",
			"packages/worker-telemetry/tsconfig.json",
		]])
	},
]

// Deployed by Tartan: the secrets come from Infisical, not 1Password. Each task
// names its own, so no other task holds them.
_ownEnvironment:     true
_ownCloudflareToken: true

// Written by the observability collector's infrastructure.cue.
let _secretFolder = "/projects/rawkode-tools/telemetry-collector"
_catalogToken: deploys.#Secret & {#folder: _secretFolder, #name: "BASIN_CATALOG_TOKEN"}

// Runs a command with the Bun workspace installed.
_inWorkspace: "../../../infrastructure/deploys/in-workspace.sh"

env: {
	SERVICE_NAME:          "telemetry-collector"
	CLOUDFLARE_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce"
}

ci: pipelines: {
	default: {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t.test, _t."retention-test", _t."summaries-test", _t.deploy]
	}

	// Only branches named for telemetry: on every branch it would hold a build
	// machine for about two minutes per push to find nothing to do. Main runs
	// the same tests.
	check: {
		providers: ["tartan"]
		when: branch: ["*telemetry*", "*/*telemetry*"]
		tasks: [_t.test, _t."retention-test", _t."summaries-test", _t."drop-empty-errors-test", _t."deploy-dry-run"]
	}

	// Daily summaries of the metrics in basin/listed.py, an hour before retention. Daily, plus manual.
	summaries: {
		providers:   ["tartan"]
		environment: "production"
		when: {
			scheduled: "23 2 * * *"
			manual:    true
		}
		tasks: [_t.summaries]
	}

	// Deletes expired rows, as set by DAYS in basin/retention.py, and metrics that have a daily summary
	// only once it has been checked. Daily, plus manual.
	retention: {
		providers:   ["tartan"]
		environment: "production"
		when: {
			scheduled: "23 3 * * *"
			manual:    true
		}
		tasks: [_t.retention]
	}

	// Manual-only read-only Basin SQL verification for telemetry.* tables.
	// Uses environment: "production" (restricted to refs/heads/main in Tartan)
	// and omits branch triggers so pushes never run it automatically.
	verify: {
		providers:   ["tartan"]
		environment: "production"
		when: manual: true
		tasks: [_t.verify]
	}

	// Manual-only guarded drop for the empty legacy 16-column telemetry.errors
	// table before recreating telemetry_errors_sink and telemetry_errors_pipeline.
	"drop-empty-errors": {
		providers:   ["tartan"]
		environment: "production"
		when: manual: true
		tasks: [_t."drop-empty-errors"]
	}
}

tasks: {
	dev: schema.#Task & {
		hermetic: false
		command:  "bun"
		args:     ["x", "wrangler", "dev"]
	}

	test: schema.#Task & {
		hermetic: false
		command:  "sh"
		args: [
			_inWorkspace,
			"sh",
			"-eu",
			"-c",
			"(cd ../../../packages/worker-telemetry && bun run check && bun run test) && (cd ../../../tools/telemetry-collector-monitor && bun test monitor.test.ts) && bun run test",
		]
		// test/e2e.mjs sends its events through Star Catcher.
		env: ALSO_INSTALL: "projects/rawkode.tools/star-catcher"
		inputs: list.Concat([_deployInputs, [
			"scripts/verify-basin.sh",
			"scripts/wrangler-deploy.test.ts",
			"test/**",
			"tools/symbolicate/**",
			schema.#ModuleFiles & {
				paths: [
					"infrastructure/bootstrap/infrastructure.cue",
					"projects/rawkode.tools/observability-collector/infrastructure.cue",
					"projects/rawkode.tools/star-catcher/package.json",
					"projects/rawkode.tools/star-catcher/src/**",
					"projects/rawkode.tools/star-catcher/tsconfig.json",
					"projects/rawkode.tools/star-catcher/wrangler.jsonc",
					"tools/telemetry-collector-monitor/monitor.ts",
					"tools/telemetry-collector-monitor/monitor.test.ts",
				]
			},
		]])
	}

	"retention-test": schema.#Task & {
		hermetic: false
		command:  "python3"
		args:     ["basin/test_retention.py"]
		inputs: [
			"basin/**",
			"flake.nix",
			"flake.lock",
			schema.#ModuleFiles & {
				paths: [
					"projects/rawkode.tools/observability-collector/basin/telemetry_errors.sql",
					"projects/rawkode.tools/observability-collector/basin/telemetry_logs.sql",
					"projects/rawkode.tools/observability-collector/basin/telemetry_metrics.sql",
					"projects/rawkode.tools/observability-collector/basin/telemetry_spans.sql",
				]
			},
		]
	}

	"summaries-test": schema.#Task & {
		hermetic: false
		command:  "python3"
		args:     ["basin/test_summarise.py"]
		inputs:   ["basin/**", "flake.nix", "flake.lock"]
	}

	"drop-empty-errors-test": schema.#Task & {
		hermetic: false
		command:  "python3"
		args:     ["basin/test_drop_empty_errors.py"]
		inputs:   ["basin/drop_empty_errors.py", "basin/test_drop_empty_errors.py", "flake.nix", "flake.lock"]
	}

	deploy: schema.#Task & {
		hermetic:  false
		command:   "bun"
		args:      ["scripts/wrangler-deploy.ts"]
		dependsOn: [_t.test]
		inputs:    _deployInputs
		env: {
			CLOUDFLARE_API_TOKEN: deploys.#Worker.CLOUDFLARE_API_TOKEN
			IP_HASH_SALT:         deploys.#Secret & {#folder: _secretFolder, #name: "IP_HASH_SALT"}
			CF_OTLP_TOKENS:       deploys.#Secret & {#folder: _secretFolder, #name: "CF_OTLP_TOKENS"}
		}
	}

	"deploy-dry-run": schema.#Task & {
		hermetic: false
		command:  "sh"
		args:     [_inWorkspace, "bun", "x", "wrangler", "deploy", "--dry-run", "--outdir", "/tmp/telemetry-collector-build"]
		// Both install the workspace, so not at the same time.
		dependsOn: [_t.test]
		inputs:    _deployInputs
	}

	// Secrets for these tasks are scoped here, not to the environment, so
	// a missing Infisical secret can't break the collector's deploy.
	retention: schema.#Task & {
		hermetic: false
		command:  "python3"
		args:     ["basin/retention.py"]
		inputs:   ["basin/retention.py", "basin/summarise.py", "basin/listed.py"]
		env: BASIN_CATALOG_TOKEN: _catalogToken
	}

	summaries: schema.#Task & {
		hermetic: false
		command:  "python3"
		args:     ["basin/summarise.py"]
		inputs:   ["basin/summarise.py", "basin/listed.py"]
		env: BASIN_CATALOG_TOKEN: _catalogToken
	}

	"drop-empty-errors": schema.#Task & {
		hermetic: false
		command:  "python3"
		args:     ["basin/drop_empty_errors.py"]
		inputs:   ["basin/drop_empty_errors.py", "flake.nix", "flake.lock"]
		env: BASIN_CATALOG_TOKEN: _catalogToken
	}

	verify: schema.#Task & {
		hermetic: false
		command:  "bash"
		args:     ["scripts/verify-basin.sh"]
		inputs: [
			"scripts/verify-basin.sh",
			"flake.nix",
			"flake.lock",
			schema.#ModuleFiles & {
				paths: [
					"infrastructure/deploys/deploys.cue",
					"infrastructure/login-check/infisical-secret.sh",
				]
			},
		]
		env: BASIN_SQL_TOKEN: deploys.#Secret & {
			#folder: "/projects/rawkode-tools/observability-collector"
			#name:   "BASIN_SQL_TOKEN"
		}
	}

	typegen: schema.#Task & {
		hermetic: false
		command:  "bun"
		args:     ["x", "wrangler", "types", "--env-interface", "CloudflareBindings"]
	}
}
