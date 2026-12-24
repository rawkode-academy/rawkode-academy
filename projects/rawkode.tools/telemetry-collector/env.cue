package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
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
	"src/**",
	"wrangler.jsonc",
]

_ciInfisicalOidc: true

// Where the observability collector's infrastructure.cue writes the catalog
// token for this project.
_basinSecret: _infisicalSecret & {secretPath: "/projects/rawkode-tools/telemetry-collector"}

env: {
	SERVICE_NAME:          "telemetry-collector"
	CLOUDFLARE_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce"
}

ci: pipelines: {
	default: {
		environment: "production"
		when: {
			branch: ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t.test, _t.deploy]
	}

	pullRequest: {
		when: pullRequest: true
		tasks: [_t.test, _t."retention-test", _t."summaries-test", _t."deploy-dry-run"]
	}

	// Daily summaries of the metrics in basin/listed.py, an hour before retention. Daily, plus manual.
	summaries: {
		environment: "production"
		when: {
			scheduled: "23 2 * * *"
			manual:   true
		}
		tasks: [_t.summaries]
	}

	// Deletes expired rows, as set by DAYS in basin/retention.py. Daily, plus manual.
	retention: {
		environment: "production"
		when: {
			scheduled: "23 3 * * *"
			manual:   true
		}
		tasks: [_t.retention]
	}
}

tasks: {
	dev: schema.#Task & {
		hermetic: false
		command:  "bun"
		args: ["x", "wrangler", "dev"]
	}

	test: schema.#Task & {
		hermetic: false
		command:  "bun"
		args: ["run", "test"]
		inputs: list.Concat([_deployInputs, [
			"test/**",
			"tsconfig.json",
			schema.#ModuleFiles & {paths: [
				"bun.lock",
				"packages/worker-telemetry/src/**",
				"projects/rawkode.tools/star-catcher/src/**",
			]},
		]])
	}

	"retention-test": schema.#Task & {
		hermetic: false
		command:  "python3"
		args: ["basin/test_retention.py"]
		inputs: ["basin/**", "flake.nix", "flake.lock"]
	}

	"summaries-test": schema.#Task & {
		hermetic: false
		command:  "python3"
		args: ["basin/test_summarise.py"]
		inputs: ["basin/**", "flake.nix", "flake.lock"]
	}

	deploy: schema.#Task & {
		hermetic: false
		command:  "bun"
		args: ["x", "wrangler", "deploy"]
		dependsOn: [_t.test]
		inputs: _deployInputs
	}

	"deploy-dry-run": schema.#Task & {
		hermetic: false
		command:  "bun"
		args: ["x", "wrangler", "deploy", "--dry-run", "--outdir", "/tmp/telemetry-collector-build"]
		inputs: _deployInputs
	}

	// Secrets for these tasks are scoped here, not to the environment, so
	// a missing Infisical secret can't break the collector's deploy.
	retention: schema.#Task & {
		hermetic: false
		command:  "python3"
		args: ["basin/retention.py"]
		inputs: ["basin/retention.py"]
		labels: ["infisical"]
		env: BASIN_CATALOG_TOKEN: _basinSecret & {secretName: "BASIN_CATALOG_TOKEN"}
	}

	summaries: schema.#Task & {
		hermetic: false
		command:  "python3"
		args: ["basin/summarise.py"]
		inputs: ["basin/summarise.py", "basin/listed.py"]
		labels: ["infisical"]
		env: BASIN_CATALOG_TOKEN: _basinSecret & {secretName: "BASIN_CATALOG_TOKEN"}
	}

	typegen: schema.#Task & {
		hermetic: false
		command:  "bun"
		args: ["x", "wrangler", "types", "--env-interface", "CloudflareBindings"]
	}
}
