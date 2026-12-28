package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/tools/check-inputs:check_inputs"
)

schema.#Project

name:        "rawkode-tools-mcp"
displayName: "MCP"

// Tasks run in this directory's flake.nix dev shell (Node), pinned by
// flake.lock.

let _t = tasks

// The deploy reads its secrets from Infisical in CI.
_ciInfisicalOidc: true

let _infrastructure = [{allowInfrastructure: ["plan", "apply", "import", "destroy"]}]

// Where the deploy's secrets live. The github-actions identity (deploys on
// main) can read this folder; the collector's infrastructure writes
// BASIN_SQL_TOKEN here.
_secret: _infisicalSecret & {secretPath: "/projects/rawkode-tools/mcp"}

env: {
	// cuenv withholds Infisical credentials from providers unless the project
	// passes them explicitly. In CI the Infisical OIDC contributor sets them.
	INFISICAL_AUTH_JWT: {
		value: schema.#ExecSecret & {command: "printenv", args: ["INFISICAL_AUTH_JWT"]}
		policies: _infrastructure
	}
	INFISICAL_MACHINE_IDENTITY_ID: {
		value: schema.#ExecSecret & {command: "printenv", args: ["INFISICAL_MACHINE_IDENTITY_ID"]}
		policies: _infrastructure
	}
}

let _npm = "npm ci --workspaces=false --no-audit --no-fund >/dev/null && "
let _sources = ["src/**", "package.json", "package-lock.json", "wrangler.jsonc", "secrets.env", "flake.nix", "flake.lock"]

// The standalone checks have no environment or Infisical label. Keep
// check and test sequential because each uses npm ci in the same directory.
ci: pipelines: check: {
	providers: ["tartan"]
	when: {
		branch:      ["main"]
		pullRequest: true
		manual:      true
		// Every task in full, every night: a push runs only what its files changed.
		scheduled: "47 1 * * *"
	}
	tasks: [_t.standalone]
}

tasks: standalone: schema.#Task & {
	description: "Validate the flake and run the project's standalone checks"
	command:     "bash"
	args: ["-euo", "pipefail", "-c", """
		nix flake check --no-build --no-write-lock-file
		# The read-only offline cache in the runner is for Tartan's docs.
		# Use the public registry with the project's lockfile and a private cache.
		export npm_config_offline=false
		export npm_config_cache="${TMPDIR:-$HOME/.cache}/npm"
		sh -c "$1"
		sh -c "$2"
		""", "standalone", _t.check.args[1], _t.test.args[1]]
	inputs: [check_inputs.#Code, schema.#ModuleFiles & {
		paths: [
			".github/workflows/rawkode-tools-mcp-checks.yml",
			"projects/rawkode.tools/env.cue",
			"env.cue", "projects/env.cue", "cue.mod/**", "cuenv.lock", "flakes/node/**",
			for path in check_inputs.#Install {path},
			"packages/guest-scope/\(check_inputs.#Code)",
		]
	}]
}

ci: pipelines: default: {
	environment: "production"
	when: {
		branch: ["main"]
		defaultBranch: true
		manual:        true
	}
	tasks: [_t.deploy]
}

// Run by hand from Actions: prints what a guest's GitHub username would see
// (their episodes and which have YouTube numbers), read-only.
ci: pipelines: preview: {
	environment: "production"
	when: manual: true
	tasks: [_t.preview]
}

tasks: [string]: hermetic: false

tasks: {
	check: schema.#Task & {
		command: "sh"
		args: ["-c", _npm + "npm run check --workspaces=false"]
		inputs: list.Concat([_sources, ["test/**", "tsconfig.json", "secrets.d.ts"]])
	}
	test: schema.#Task & {
		command: "sh"
		args: ["-c", _npm + "npm test --workspaces=false"]
		inputs: list.Concat([_sources, ["test/**"]])
	}

	// CI on main: tests, then deploys the Worker with its secret from
	// Infisical.
	deploy: schema.#Task & {
		command: "sh"
		args: ["-c", _npm + "npm test --workspaces=false && npx --no-install wrangler deploy --secrets-file secrets.env"]
		inputs: list.Concat([_sources, ["env.cue", "test/**"]])
		labels: ["infisical"]
		env: BASIN_SQL_TOKEN: _secret & {secretName: "BASIN_SQL_TOKEN"}
	}

	preview: schema.#Task & {
		command: "sh"
		args: ["-c", _npm + "node --experimental-transform-types scripts/preview-guest.ts icepuma"]
		inputs: list.Concat([_sources, ["scripts/preview-guest.ts"]])
		labels: ["infisical"]
		env: BASIN_SQL_TOKEN: _secret & {secretName: "BASIN_SQL_TOKEN"}
	}
}
