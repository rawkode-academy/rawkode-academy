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

_ciInfisicalOidc:           true
_ciInfisicalInfrastructure: true

let _infrastructure = [{allowInfrastructure: ["plan", "apply", "import", "destroy"]}]

// Where infrastructure.cue writes the Basin tokens.
_basinSecret: _infisicalSecret & {secretPath: "/projects/rawkode-tools/telemetry-collector"}

env: {
	SERVICE_NAME:          "telemetry-collector"
	CLOUDFLARE_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce"

	// cuenv withholds Infisical credentials from providers unless the project
	// passes them explicitly. The Infisical provider logs in with these; in CI
	// the Infisical OIDC contributor sets them.
	INFISICAL_AUTH_JWT: {
		value: schema.#ExecSecret & {command: "printenv", args: ["INFISICAL_AUTH_JWT"]}
		policies: _infrastructure
	}
	INFISICAL_MACHINE_IDENTITY_ID: {
		value: schema.#ExecSecret & {command: "printenv", args: ["INFISICAL_MACHINE_IDENTITY_ID"]}
		policies: _infrastructure
	}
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
		tasks: [_t.test, _t."retention-test", _t."deploy-dry-run"]
	}

	// Deletes expired rows (errors after 180 days, logs after 7) and keeps the
	// catalog's snapshot expiry in step. Daily, plus manual.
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
		args: ["x", "wrangler", "dev", "--env", "staging"]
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

	// The staging collector. A production one is added with the production lake.
	deploy: schema.#Task & {
		hermetic: false
		command:  "bun"
		args: ["x", "wrangler", "deploy", "--env", "staging"]
		dependsOn: [_t.test]
		inputs: _deployInputs
	}

	"deploy-dry-run": schema.#Task & {
		hermetic: false
		command:  "bun"
		args: ["x", "wrangler", "deploy", "--env", "staging", "--dry-run", "--outdir", "/tmp/telemetry-collector-build"]
		inputs: _deployInputs
	}

	// Secrets for these tasks are scoped here, not to the environment, so
	// a missing Infisical secret can't break the collector's deploy.
	retention: schema.#Task & {
		hermetic: false
		command:  "python3"
		args: ["basin/retention.py"]
		inputs: ["basin/retention.py", "infrastructure.cue"]
		labels: ["infisical"]
		env: BASIN_CATALOG_TOKEN: _basinSecret & {secretName: "BASIN_CATALOG_TOKEN"}
	}

	typegen: schema.#Task & {
		hermetic: false
		command:  "bun"
		args: ["x", "wrangler", "types", "--env-interface", "CloudflareBindings"]
	}
}
