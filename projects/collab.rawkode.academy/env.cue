package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
)

schema.#Project

name: "rawkode-academy-collab"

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
		tasks: [_t.deploy]
	}

	// Pull requests run the checks and tests; there is no fictional preview.
	pullRequest: {
		environment: "production"
		when: pullRequest: true
		tasks: [_t.check, _t.test, _t.fingerprinterDryRun]
	}
}

tasks: [string]: hermetic: false

tasks: {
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

	// The fingerprint dispatcher (fingerprinter/): a queue consumer Worker that runs
	// the collab-fingerprint-job Cloud Run job for each new cut. Pull requests only
	// bundle it. Deploying it is a separate, ordered step (see fingerprinter/README.md):
	// the queue, the R2 notification, the job and its permissions must exist first.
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
