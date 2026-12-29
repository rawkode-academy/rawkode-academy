package cuenv

import (
	"strings"

	"github.com/cuenv/cuenv/schema"
	api "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/api:cuenv"
)

// Use the API's build commands. Changes to either command require review.
// The production deploy and its environment stay with the owning project.
let _collect = api.tasks.collectSchemas & {command: "bun", args: ["run", "scripts/collect-schemas.ts"]}
let _compose = api.tasks.compose & {command: "bun", args: ["run", "scripts/compose.ts"]}
_apiRoot: "projects/rawkode.academy/api"
let _apiWorkspace = tasks.workspace

tasks: apiGateway: schema.#Task & {
	hermetic:  false
	dir:       {from: "module", path: _apiRoot}
	dependsOn: [_apiWorkspace]
	env: {
		CLOUDFLARE_LOAD_DEV_VARS_FROM_DOT_ENV: "false"
		WRANGLER_SEND_METRICS:                 "false"
		WRANGLER_LOAD_DOT_ENV:                 "false"
	}
	command: "bash"
	args: ["-euo", "pipefail", "-c", """
		root=$(git rev-parse --show-toplevel)
		cd "$root"
		for var in CUENV_ENVIRONMENT CLOUDFLARE_API_TOKEN CLOUDFLARE_API_KEY CF_API_TOKEN CF_API_KEY INFISICAL_AUTH_JWT OP_SERVICE_ACCOUNT_TOKEN TARTAN_ID_TOKEN_SECRET; do
			if [[ -n ${!var:-} ]]; then
				echo "The API bundle check requires a runner without credentials" >&2
				exit 1
			fi
		done
		work=$(mktemp -d)
		trap 'rm -rf -- "$work"' EXIT
		export HOME="$work/home" XDG_CONFIG_HOME="$work/config" WRANGLER_LOG_PATH="$work/wrangler.log"
		mkdir -m 700 "$HOME" "$XDG_CONFIG_HOME"
		# publish.ts writes schema.gql beside each read model. Generate
		# into a private tree so a stale file cannot satisfy collection.
		tar --exclude=node_modules --exclude=.wrangler --exclude='.env*' --exclude='*.env' --exclude='.dev.vars*' \\
			--exclude=schema.gql --exclude=schemas --exclude=supergraph.graphql \\
			-cf - \(_apiRoot) projects/rawkode.academy/platform | tar -C "$work" -xf -
		for dir in . \(_apiRoot) projects/rawkode.academy/platform/*; do
			if [[ -d $dir/node_modules ]]; then
				ln -s "$root/$dir/node_modules" "$work/$dir/node_modules"
			fi
		done
		ln -s "$root/packages" "$work/packages"
		cd "$work/\(_apiRoot)"
		\(_collect.command) \(strings.Join(_collect.args, " "))
		\(_compose.command) \(strings.Join(_compose.args, " "))
		test -s supergraph.graphql
		bun "$root/tools/academy-service-checks/api.ts"
		./node_modules/.bin/wrangler deploy --dry-run --outdir "$work/bundle"
		test -s "$work/bundle/index.js"
		"""]
	inputs: [schema.#ModuleFiles & {
		paths: [
			"\(_apiRoot)/**",
			// Retain mirror edits as triggers without requiring the YAML to exist.
			"{projects/rawkode.academy/platform/env.cue,.github/workflows/\(api.name)-default.yml}",
			"projects/rawkode.academy/platform/*/service.cue",
			"projects/rawkode.academy/platform/*/env.cue",
			"projects/rawkode.academy/platform/*/package.json",
			for input in _collect.inputs[1:] {input.paths[0]},
		]
	}]
}
