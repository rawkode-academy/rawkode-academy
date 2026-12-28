package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/tools/check-inputs:check_inputs"
)

schema.#Project

name:        "rawkode-academy-platform-youtube-sync"
displayName: "YouTube Sync"

// Writes video metadata (title, description footer) to the Academy YouTube
// channel from the Academy catalogue. Its write credential is separate from
// youtube-control's read-only one. Tasks run in this directory's flake.nix dev
// shell, pinned by flake.lock, so nothing depends on system or uv-downloaded
// toolchains (which don't run on NixOS).

let _t = tasks

// The deploy and the plan/apply tasks read their secrets from Infisical in CI.
_ciInfisicalOidc: true

let _infrastructure = [{allowInfrastructure: ["plan", "apply", "import", "destroy"]}]

// Where `cuenv task consent` writes the Google OAuth client, the write refresh
// token and the admin token CI uses to call the Worker. The github-actions
// identity (deploys on main) reads this folder; the path mirrors the monorepo.
_syncSecret: _infisicalSecret & {secretPath: "/projects/rawkode-academy/platform/youtube-sync"}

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
		scheduled: "42 1 * * *"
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
		python -I -c "import google_auth_oauthlib, py_compile; py_compile.compile('scripts/consent.py', doraise=True)"
		bash -n scripts/call.sh
		""", "standalone", _t.check.args[1], _t.test.args[1]]
	inputs: [check_inputs.#Code, schema.#ModuleFiles & {
		paths: [
			".github/workflows/youtube-sync-checks.yml",
			".github/workflows/youtube-sync-monitor.yml",
			"projects/rawkode.academy/env.cue", "projects/rawkode.academy/platform/env.cue",
			"env.cue", "projects/env.cue", "cue.mod/**", "cuenv.lock", "flakes/node/**",
			for path in check_inputs.#Install {path},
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

// Run by hand from Actions: reads live YouTube, writes a plan to D1 and puts
// the diff report in the job summary. Writes nothing to YouTube.
ci: pipelines: plan: {
	environment: "production"
	when: manual: true
	tasks: [_t.plan]
}

// Run by hand from Actions: applies what apply.json allows from the latest
// plan. apply.json starts as a dry run of one video; its commit is the approval.
ci: pipelines: apply: {
	environment: "production"
	when: manual: true
	tasks: [_t.apply]
}

// Alert (scheduleIssues in tartan.cue). The plan runs daily at 09:47 UTC; the first check after it
// is 10:17, then every six hours. A dead letter is a YouTube write that needs a person, not an
// outage, so an hourly check gained nothing over this.
ci: pipelines: monitor: {
	providers:   ["tartan"]
	environment: "monitoring"
	when: {
		scheduled: "17 4,10,16,22 * * *"
		manual:    true
	}
	tasks: [_t.monitor]
}

tasks: [string]: hermetic: false

tasks: {
	monitor: schema.#Task & {
		description: "Fail when the daily plan is stale, has drift or errors, or the queue gave up on a video"
		command:     "node"
		args: ["--experimental-transform-types", "scripts/run-monitor.ts"]
		inputs: ["scripts/monitor.ts", "scripts/run-monitor.ts"]
	}

	check: schema.#Task & {
		command: "sh"
		args: ["-c", _npm + "npm run check --workspaces=false"]
		inputs: list.Concat([_sources, ["test/**", "tsconfig.json", "secrets.d.ts"]])
	}
	test: schema.#Task & {
		command: "sh"
		args: ["-c", _npm + "npm test --workspaces=false"]
		inputs: list.Concat([_sources, ["test/**", "migrations/**"]])
	}

	// CI on main: tests, applies D1 migrations, creates the queues if missing, then deploys the Worker with its
	// secrets from Infisical. Fails if `cuenv task consent` hasn't stored them yet.
	deploy: schema.#Task & {
		command: "sh"
		args: ["-c", _npm + "npm test --workspaces=false && npx --no-install wrangler d1 migrations apply DB --remote && for q in platform-youtube-sync platform-youtube-sync-dlq platform-video-updated platform-video-updated-dlq; do npx --no-install wrangler queues info $q >/dev/null 2>&1 || npx --no-install wrangler queues create $q; done && npx --no-install wrangler deploy --secrets-file secrets.env"]
		inputs: list.Concat([_sources, ["env.cue", "test/**", "migrations/**"]])
		labels: ["infisical"]
		env: {
			YOUTUBE_SYNC_CLIENT_ID: _syncSecret & {secretName: "YOUTUBE_SYNC_CLIENT_ID"}
			YOUTUBE_SYNC_CLIENT_SECRET: _syncSecret & {secretName: "YOUTUBE_SYNC_CLIENT_SECRET"}
			YOUTUBE_SYNC_REFRESH_TOKEN: _syncSecret & {secretName: "YOUTUBE_SYNC_REFRESH_TOKEN"}
			SYNC_ADMIN_TOKEN: _syncSecret & {secretName: "SYNC_ADMIN_TOKEN"}
		}
	}

	// Run by hand, once, and again whenever a sync fails with
	// reauthorization_required: Google consent in the browser (write access to
	// the Academy channel's video metadata), credential to Infisical, then the
	// deploy workflow. Logs in to Infisical as the bootstrap machine identity.
	consent: schema.#Task & {
		command: "python"
		args: ["-I", "scripts/consent.py"]
		inputs: ["scripts/consent.py"]
		env: {
			INFISICAL_UNIVERSAL_AUTH_CLIENT_ID: schema.#OnePasswordRef & {ref: "op://Employee/Infisical/machine-identity/client-id"}
			INFISICAL_UNIVERSAL_AUTH_CLIENT_SECRET: schema.#OnePasswordRef & {ref: "op://Employee/Infisical/machine-identity/client-secret"}
			GOOGLE_OAUTH_CLIENT_ID: schema.#OnePasswordRef & {ref: "op://Employee/565nub77bcoxqd5a77kbdets3q/youtube-control/client-id"}
			GOOGLE_OAUTH_CLIENT_SECRET: schema.#OnePasswordRef & {ref: "op://Employee/565nub77bcoxqd5a77kbdets3q/youtube-control/client-secret"}
		}
	}

	plan: schema.#Task & {
		command: "bash"
		args: ["scripts/call.sh", "plan"]
		inputs: ["scripts/call.sh"]
		labels: ["infisical"]
		env: SYNC_ADMIN_TOKEN: _syncSecret & {secretName: "SYNC_ADMIN_TOKEN"}
	}

	apply: schema.#Task & {
		command: "bash"
		args: ["scripts/call.sh", "apply"]
		inputs: ["scripts/call.sh", "apply.json"]
		labels: ["infisical"]
		env: SYNC_ADMIN_TOKEN: _syncSecret & {secretName: "SYNC_ADMIN_TOKEN"}
	}
}
