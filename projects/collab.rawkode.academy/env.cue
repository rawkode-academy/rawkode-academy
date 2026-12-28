package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/tools/check-inputs:check_inputs"
)

schema.#Project

name:        "rawkode-academy-collab"
displayName: "Collaboration"
group:       "Rawkode Academy"

// Tasks run in this directory's flake.nix dev shell (Node), pinned by
// flake.lock. Sign-in is a public PKCE client of id.rawkode.academy and
// sessions are opaque ids in KV. Data comes from the federated API through the
// gateway service binding. Cloudflare access comes from the repository-wide
// token. The only secrets are the drafts bucket's S3 credentials, which
// infrastructure/review-drafts creates and writes to Infisical; the deploy
// reads them.

let _t = tasks

_ciInfisicalOidc: true

let _infrastructure = [{allowInfrastructure: ["plan", "apply", "import", "destroy"]}]

_draftsSecret: _infisicalSecret & {secretPath: "/projects/collab-rawkode-academy"}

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

let _npm = "npm ci --workspaces=false --no-audit --no-fund >/dev/null && npm run design-system --workspaces=false >/dev/null && "
let _sources = ["src/**", "package.json", "package-lock.json", "astro.config.mjs", "wrangler.jsonc", "tsconfig.json", "flake.nix", "flake.lock", "secrets.env", "fingerprinter/**"]

let _ds = [schema.#ModuleFiles & {paths: ["packages/design-system/**"]}]

ci: pipelines: {
	default: {
		environment: "production"
		when: {
			branch: ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t.deploy, _t.fingerprinterDeploy]
	}

	// Pull requests run the checks and tests; there is no fictional preview.
	pullRequest: {
		environment: "production"
		when: pullRequest: true
		tasks: [_t.check, _t.test, _t.fingerprinterDryRun]
	}

	// Secretless Tartan check: runs without production environment or Infisical
	// credentials. Validates the flake, builds the design system, runs Astro/TS
	// checks and tests, and dry-run bundles the fingerprinter Worker without
	// Docker (--containers-rollout=none; Dockerfile build stays on GitHub until
	// BuildKit parity is verified).
	check: {
		providers: ["tartan"]
		when: {
			branch:      ["main"]
			pullRequest: true
			manual:      true
			// Every task in full, every night: a push runs only what its files changed.
			scheduled: "22 1 * * *"
		}
		tasks: [_t.standalone]
	}
}

tasks: [string]: hermetic: false

tasks: {
	standalone: schema.#Task & {
		description: "Validate the flake, check, test, and dry-run bundle the collab fingerprinter Worker without production credentials"
		command:     "bash"
		args: ["-euo", "pipefail", "-c", """
			nix flake check --no-build --no-write-lock-file
			# The read-only offline cache in the runner is for Tartan's docs.
			# Use the public registry with the project's lockfile and a private cache.
			export npm_config_offline=false
			export npm_config_cache="${TMPDIR:-$HOME/.cache}/npm"
			export ASTRO_TELEMETRY_DISABLED=1
			export WRANGLER_SEND_METRICS=false
			npm ci --workspaces=false --no-audit --no-fund >/dev/null
			npm run design-system --workspaces=false >/dev/null
			npm run check --workspaces=false
			npm test --workspaces=false
			work=$(mktemp -d)
			trap 'rm -rf "$work"' EXIT
			npx --no-install wrangler deploy -c fingerprinter/wrangler.jsonc --dry-run --containers-rollout=none --outdir "$work/fingerprinter"
			test -n "$(find "$work/fingerprinter" -type f \\( -name '*.js' -o -name '*.mjs' \\) -size +0c -print -quit)"
			"""]
		inputs: [check_inputs.#Code, schema.#ModuleFiles & {
			paths: [
				"{projects/env.cue,.github/workflows/rawkode-academy-collab-pullrequest.yml}",
				"packages/design-system/\(check_inputs.#Code)",
				"env.cue", "cue.mod/**", "cuenv.lock", "flakes/node/**",
				for path in check_inputs.#Install {path},
			]
		}]
	}

	check: schema.#Task & {
		command: "sh"
		args: ["-c", _npm + "npm run check --workspaces=false"]
		inputs: list.Concat([_sources, ["test/**"], _ds])
	}
	test: schema.#Task & {
		command: "sh"
		args: ["-c", _npm + "npm test --workspaces=false"]
		inputs: list.Concat([_sources, ["test/**"], _ds])
	}

	// Uploads the drafts bucket credentials as Worker secrets with the deploy.
	// Fails until infrastructure/review-drafts has written them to Infisical.
	deploy: schema.#Task & {
		command: "sh"
		args: ["-c", _npm + "npm run check --workspaces=false && npm test --workspaces=false && npm run build --workspaces=false && npx --no-install wrangler deploy --secrets-file secrets.env"]
		inputs: list.Concat([_sources, ["env.cue", "test/**"], _ds])
		labels: ["infisical"]
		env: {
			DRAFTS_READ_ACCESS_KEY_ID: _draftsSecret & {secretName: "DRAFTS_READ_ACCESS_KEY_ID"}
			DRAFTS_READ_SECRET_ACCESS_KEY: _draftsSecret & {secretName: "DRAFTS_READ_SECRET_ACCESS_KEY"}
			DRAFTS_WRITE_ACCESS_KEY_ID: _draftsSecret & {secretName: "DRAFTS_WRITE_ACCESS_KEY_ID"}
			DRAFTS_WRITE_SECRET_ACCESS_KEY: _draftsSecret & {secretName: "DRAFTS_WRITE_SECRET_ACCESS_KEY"}
		}
	}

	// The fingerprinter (fingerprinter/): a queue consumer Worker that fingerprints
	// each new cut in a Cloudflare Container. Pull requests only bundle it and
	// build its image; main deploys it after the portal, creating its queues and
	// the R2 notification first if they are missing.
	fingerprinterDryRun: schema.#Task & {
		command: "sh"
		args: ["-c", _npm + "npm run fingerprinter:dry-run --workspaces=false"]
		inputs: list.Concat([_sources, ["env.cue", "test/**"], _ds])
	}

	fingerprinterDeploy: schema.#Task & {
		command: "sh"
		args: ["-c", _npm + "npm test --workspaces=false && npm run fingerprinter:deploy --workspaces=false"]
		inputs: list.Concat([_sources, ["env.cue", "test/**"], _ds])
		labels: ["infisical"]
		env: {
			DRAFTS_READ_ACCESS_KEY_ID: _draftsSecret & {secretName: "DRAFTS_READ_ACCESS_KEY_ID"}
			DRAFTS_READ_SECRET_ACCESS_KEY: _draftsSecret & {secretName: "DRAFTS_READ_SECRET_ACCESS_KEY"}
			DRAFTS_WRITE_ACCESS_KEY_ID: _draftsSecret & {secretName: "DRAFTS_WRITE_ACCESS_KEY_ID"}
			DRAFTS_WRITE_SECRET_ACCESS_KEY: _draftsSecret & {secretName: "DRAFTS_WRITE_SECRET_ACCESS_KEY"}
		}
	}

}
