package cuenv

import (
	"list"
	"strings"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/infrastructure/deploys"
)

schema.#Project

name:        "rawkode-dev-deploy"
displayName: "Rawkode Dev deploy"

// Production deploy pipeline on Tartan for `projects/rawkode.dev`. Lives in
// its own project outside `projects/rawkode.dev/` (whose GitHub site workflows
// read 1Password secrets unavailable to Tartan jobs) and separate from
// `tools/sites-deploy/` so enabling `push(main)` deploys does not invalidate
// sibling production site pipelines.
//
// Mirrors `projects/rawkode.dev/env.cue` and the proven `rawkode-dev` trial
// task in `tools/sites-deploy/env.cue` without importing
// `projects/rawkode.dev:cuenv` (whose `infrastructure.cue` imports gitignored
// Terraform provider schemas).
//
// Rollback:
//  - Roll back the Worker with `bun x wrangler rollback` from
//    `projects/rawkode.dev` with CLOUDFLARE_ACCOUNT_ID and
//    CLOUDFLARE_API_TOKEN set, or re-run `rawkode-dev-default.yml` while it
//    remains active.
//  - D1 migrations in `ALTERAN_DB` are forward-only; rolling back Worker code
//    does not revert applied schema or data migrations.

let _t = tasks

// Deployed by Tartan: credentials come from Infisical, not 1Password.
_ownEnvironment:     true
_ownCloudflareToken: true

env: {
	CLOUDFLARE_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce"
	environment: production: deploys.#Worker
}

ci: pipelines: {
	deploy: {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t.deploy]
	}
}

tasks: [string]: hermetic: false

let _astroWorkerEnv = {
	WRANGLER_SEND_METRICS:                 "false"
	WRANGLER_LOAD_DOT_ENV:                 "false"
	CLOUDFLARE_LOAD_DEV_VARS_FROM_DOT_ENV: "false"
	CLOUDFLARE_CF_FETCH_ENABLED:           "false"
	ASTRO_TELEMETRY_DISABLED:              "1"
	NODE_OPTIONS:                          "--dns-result-order=ipv4first"
}

// Explicit `--config wrangler.jsonc` prevents Wrangler from following
// `.wrangler/deploy/config.json` after build.
let _rawkodeDevCmd = strings.Join([
	"env -u CLOUDFLARE_API_TOKEN bun run build",
	"bun x wrangler d1 migrations apply ALTERAN_DB --remote --config wrangler.jsonc",
	"bun run deploy",
	"env -u CLOUDFLARE_API_TOKEN bun run scripts/verify.ts",
], " && ")

let _rawkodeDevScript = #"""
	root=$(git rev-parse --show-toplevel)
	work=$(mktemp -d)
	trap 'rm -rf -- "$work"' EXIT
	# Sharp loads libstdc++ through Bun. The Linux pilot ships Node's pinned
	# library without a system copy or default fonts for SVG text.
	if [ "$(uname -s)" = Linux ]; then
		cxx=$(node -p 'process.report.getReport().sharedObjects.find(p => p.endsWith("/libstdc++.so.6")) ?? ""')
		if [ -n "$cxx" ]; then
			export LD_LIBRARY_PATH="${cxx%/*}${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
		fi
	fi
	mkdir -m 700 "$work/fonts" "$work/cache"
	cp "$root/projects/rawkode.academy/mobile/assets/fonts/RedHatText.ttf" "$work/fonts/"
	export XDG_CACHE_HOME="$work/cache"
	export FONTCONFIG_FILE="$work/fonts.conf"
	printf '%s\n' '<fontconfig><dir prefix="relative">fonts</dir><cachedir prefix="xdg">fontconfig</cachedir></fontconfig>' >"$FONTCONFIG_FILE"
	sh -ec "$1"
	"""#

let _inputs = schema.#ModuleFiles & {
	paths: list.Concat([deploys.#WorkspaceFiles, [
		"cue.mod/module.cue",
		"env.cue",
		"infrastructure/deploys/deploys.cue",
		"tools/rawkode-dev-deploy/env.cue",
		"projects/rawkode.academy/mobile/assets/fonts/RedHatText.ttf",
		"projects/rawkode.dev/astro.config.mjs",
		"projects/rawkode.dev/env.cue",
		"projects/rawkode.dev/ids.cue",
		"projects/rawkode.dev/infrastructure.cue",
		"projects/rawkode.dev/package.json",
		"projects/rawkode.dev/panda.config.ts",
		"projects/rawkode.dev/patches/**",
		"projects/rawkode.dev/postcss.config.cjs",
		"projects/rawkode.dev/public/**",
		"projects/rawkode.dev/scripts/generate-og.mjs",
		"projects/rawkode.dev/scripts/verify.ts",
		"projects/rawkode.dev/src/**",
		"projects/rawkode.dev/tsconfig.json",
		"projects/rawkode.dev/wrangler.cue",
	]])
}

tasks: deploy: schema.#Task & {
	description: "Build, migrate, deploy, and verify rawkode.dev on Cloudflare Workers"
	command:     "sh"
	args: [
		"-euc",
		"""
			root=$(git rev-parse --show-toplevel)
			cd "$root/projects/rawkode.dev"
			exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -euc "$1" rawkode-dev "$2"
			""",
		"rawkode-dev",
		_rawkodeDevScript,
		_rawkodeDevCmd,
	]
	env:    _astroWorkerEnv
	inputs: [_inputs]
}
