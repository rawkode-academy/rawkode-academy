package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/infrastructure/deploys"
)

schema.#Project

name:        "rawkode-tools-observability-collector"
displayName: "Observability Collector"

// Tools (Bun, Node, curl, and Python with PyIceberg for basin/) come from
// flake.nix, locally and in CI.

let _t = tasks

let _deployInputs = [
	"env.cue",
	"flake.lock",
	"flake.nix",
	"package.json",
	"src/**",
	"tsconfig.json",
	"wrangler.jsonc",
	schema.#ModuleFiles & {paths: deploys.#WorkspaceFiles},
]

let _infraInputs = [
	"env.cue",
	"infrastructure.cue",
	"basin/archive.sql",
	"basin/typed.sql",
	"basin/telemetry_errors.sql",
	"basin/telemetry_logs.sql",
	"basin/telemetry_metrics.sql",
	"basin/telemetry_spans.sql",
	schema.#ModuleFiles & {
		paths: [
			"cue.mod/**",
			"infrastructure/deploys/with-tartan-infisical.sh",
		]
	},
]

// Deployed and maintained by Tartan: secrets come from Infisical, not 1Password.
_ownEnvironment:     true
_ownCloudflareToken: true

// Runs a command with the Bun workspace installed.
_inWorkspace: "../../../infrastructure/deploys/in-workspace.sh"

// Non-secret UUID for the tartan-read-write Infisical identity (infrastructure/bootstrap).
_tartanReadWriteIdentityId: "b558b8f9-8ca1-47e7-a7e4-9b58c40de573"

// Pinned nixpkgs matching infrastructure/deploys/deploys.cue so curl and jq are
// available inside the infrastructure-apply task regardless of flake.nix.
let _nixpkgs = "github:NixOS/nixpkgs/5845f98838c97f955775009bea141c8e442b692c?narHash=sha256-9VCZAHS3oQT7vzDKhjNkBHUmtvBx/83xRaDsR0+qYyc="

let _infrastructure = [{allowInfrastructure: ["plan", "apply", "import", "destroy"]}]

// Written by infrastructure.cue.
_catalogToken: deploys.#Secret & {#folder: "/projects/rawkode-tools/observability-collector", #name: "BASIN_CATALOG_TOKEN"}

// Re-declare context-scoped Cloudflare tokens because _ownCloudflareToken skips
// the root env.cue block (which would otherwise pull a 1Password reference for
// workload runs).
contexts: {
	plan:  schema.#When & {infrastructure: "plan"}
	apply: schema.#When & {infrastructure: "apply|import|destroy|state-remove"}
}

env: {
	SERVICE_NAME:          "observability-collector"
	CLOUDFLARE_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce"

	context: {
		plan: CLOUDFLARE_API_TOKEN:  _readOnly & {secretName: "CLOUDFLARE_API_TOKEN"}
		apply: CLOUDFLARE_API_TOKEN: _readWrite & {secretName: "CLOUDFLARE_ROOT_TOKEN"}
	}

	// cuenv withholds Infisical credentials from providers unless the project
	// passes them explicitly. The Infisical provider logs in with these; in
	// Tartan infrastructure applies infrastructure/deploys/with-tartan-infisical.sh
	// exchanges the job's workload identity and exports them before execing cuenv.
	INFISICAL_AUTH_JWT: {
		value:    schema.#ExecSecret & {command: "printenv", args: ["INFISICAL_AUTH_JWT"]}
		policies: _infrastructure
	}
	INFISICAL_MACHINE_IDENTITY_ID: {
		value:    schema.#ExecSecret & {command: "printenv", args: ["INFISICAL_MACHINE_IDENTITY_ID"]}
		policies: _infrastructure
	}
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
		tasks: [_t.deploy]
	}

	// Compaction and snapshot expiry aren't in the Cloudflare provider yet,
	// so infrastructure.cue can't enable them. Runs on main when the script or
	// the infrastructure (and so the catalog token) changes.
	maintenance: {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t.maintenance]
	}

	// Approval-gated by tartan.cue (environments.infrastructure has approval: true
	// and branches: ["main"]). Unrelated pushes skip via _infraInputs.
	"infrastructure-apply": {
		providers:   ["tartan"]
		environment: "infrastructure"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t."infrastructure-apply"]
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
		args:     [_inWorkspace, "bun", "test"]
		inputs:   list.Concat([_deployInputs, ["basin/**", "test/**"]])
	}

	deploy: schema.#Task & {
		hermetic:  false
		command:   "sh"
		args:      [_inWorkspace, "bun", "x", "wrangler", "deploy"]
		dependsOn: [_t.test]
		inputs:    _deployInputs
		env: CLOUDFLARE_API_TOKEN: deploys.#Worker.CLOUDFLARE_API_TOKEN
	}

	// Secrets for these tasks are scoped here, not to the environment, so
	// a missing Infisical secret can't break the collector's deploy.
	maintenance: schema.#Task & {
		hermetic: false
		command:  "bash"
		args:     ["basin/maintenance.sh"]
		inputs: [
			"basin/maintenance.sh",
			"infrastructure.cue",
			schema.#ModuleFiles & {
				paths: [
					"infrastructure/deploys/deploys.cue",
					"infrastructure/login-check/infisical-secret.sh",
				]
			},
		]
		env: BASIN_CATALOG_TOKEN: _catalogToken
	}

	// Exchanges the Tartan workload identity for an Infisical-audience JWT,
	// unsets CUENV_ENVIRONMENT so state resolves to the un-env'd stack key,
	// and runs init + apply from the repository root.
	"infrastructure-apply": schema.#Task & {
		hermetic: false
		command:  "nix"
		args: [
			"shell",
			_nixpkgs + "#curl",
			_nixpkgs + "#jq",
			"-c",
			"sh",
			"../../../infrastructure/deploys/with-tartan-infisical.sh",
			_tartanReadWriteIdentityId,
			"--",
			"sh",
			"-eu",
			"-c",
			"""
				unset CUENV_ENVIRONMENT
				cd "$(git rev-parse --show-toplevel)"
				cuenv infra init --path projects/rawkode.tools/observability-collector
				cuenv infrastructure apply --yes --path projects/rawkode.tools/observability-collector
				""",
		]
		env: {
			TARTAN_ID_TOKEN_URL:    schema.#EnvPassthrough
			TARTAN_ID_TOKEN_SECRET: schema.#EnvPassthrough
		}
		inputs: _infraInputs
	}

	typegen: schema.#Task & {
		hermetic: false
		command:  "bun"
		args:     ["x", "wrangler", "types", "--env-interface", "CloudflareBindings"]
	}
}
