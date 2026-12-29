package cuenv

import (
	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/tools/check-inputs:check_inputs"
)

// Work from the checked-out commit. Full sync can rewrite cuenv.lock, and
// the root install differs from the filtered install shared by the Workers.
tasks: identityFlake: schema.#Task & {
	description: "Check the Identity flake and build from the frozen workspace"
	hermetic:    false
	command:     "bash"
	env: {
		CI:                       "true"
		ASTRO_TELEMETRY_DISABLED: "1"
		WRANGLER_SEND_METRICS:    "false"
	}
	args: ["-euo", "pipefail", "-c", """
		cd "$(git rev-parse --show-toplevel)"
		for var in CUENV_ENVIRONMENT CLOUDFLARE_API_TOKEN OP_SERVICE_ACCOUNT_TOKEN INFISICAL_AUTH_JWT; do
			if [[ -n ${!var:-} ]]; then
				echo "Identity checks must run outside deployment environments" >&2
				exit 1
			fi
		done
		# A full sync rechecks provider executables and signed archives,
		# even when the generated imports are already present.
		export TF_PLUGIN_CACHE_DIR=/opt/tartan-cache/providers
		if [[ ! -d "$TF_PLUGIN_CACHE_DIR/registry.terraform.io" || -w "$TF_PLUGIN_CACHE_DIR" ]]; then
			echo "A read-only cache of the pinned providers is required. Check the runner image." >&2
			exit 1
		fi
		head=$(git rev-parse --verify HEAD)
		work=$(mktemp -d "$HOME/identity-check.XXXXXXXX")
		trap 'rm -rf -- "$work"' EXIT
		git clone --quiet --shared --no-checkout -- . "$work/checkout"
		cd "$work/checkout"
		git checkout --quiet --detach "$head"
		test "$(git rev-parse HEAD)" = "$head"
		# Report drift on failures too, without printing lock contents.
		trap 'git diff --no-ext-diff --no-textconv --numstat HEAD -- cuenv.lock; rm -rf -- "$work"' EXIT
		cuenv sync -A
		(cd projects/rawkode.academy/identity && nix flake check --no-build --no-write-lock-file)
		cuenv exec -- bun install --frozen-lockfile --ignore-scripts
		cuenv task --path projects/rawkode.academy/identity build
		"""]
	inputs: [schema.#ModuleFiles & {
		paths: [
			for path in check_inputs.#EveryProject {path},
			for path in check_inputs.#Install {path},
			// Unlike `cuenv sync codegen`, a full sync locks the flake of every project.
			"**/flake.lock",
			"projects/rawkode.academy/identity/\(check_inputs.#Code)",
			"tools/academy-service-checks/env.cue",
			"tools/academy-service-checks/identity.cue",
			"tools/academy-service-checks/identity.test.ts",
			// Each cuenv file glob must match. env.cue always exists, so the
			// mirror workflow can be retired without breaking the glob.
			"{env.cue,.github/workflows/rawkode-academy-identity-flake-pr.yml}",
			"cuenv.lock", "cue.mod/**",
			"flake.nix", "flakes/**",
			"projects/env.cue", "projects/rawkode.academy/env.cue",
		]
	}]
}
