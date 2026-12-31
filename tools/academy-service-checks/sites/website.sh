#!/usr/bin/env bash
set -euo pipefail
root=$(git rev-parse --show-toplevel)
[[ "$PWD" = "$root/projects/rawkode.academy/website" ]]
for key in CUENV_ENVIRONMENT CLOUDFLARE_API_TOKEN CLOUDFLARE_API_KEY CF_API_TOKEN CF_API_KEY OP_SERVICE_ACCOUNT_TOKEN INFISICAL_AUTH_JWT BASIN_SQL_TOKEN GRAFANA_SOURCEMAP_API_KEY CACHE_INVALIDATION_TOKEN TURNSTILE_SECRET_KEY TURNSTILE_SITE_KEY TARTAN_ID_TOKEN_SECRET; do
	if [[ -n ${!key:-} ]]; then
		echo "Website checks must run without deployment credentials" >&2
		exit 1
	fi
done

# Astro reads dotenv files automatically. This check only accepts the
# committed site with its public defaults, even on a reused local runner.
shopt -s nullglob
for file in .env .env.* .dev.vars .dev.vars.*; do
	if [[ -e $file || -L $file ]]; then
		echo "Website checks require a clean environment" >&2
		exit 1
	fi
done

# Keep the build independent of local logins, remote bindings and metadata.
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir -m 700 "$work/home" "$work/config"
export HOME="$work/home" XDG_CONFIG_HOME="$work/config" WRANGLER_LOG_PATH="$work/wrangler.log"
export WRANGLER_LOAD_DOT_ENV=false CLOUDFLARE_LOAD_DEV_VARS_FROM_DOT_ENV=false
export CLOUDFLARE_CF_FETCH_ENABLED=false
# Match the preview's login gate, never the development bypass.
export DISABLE_GAME_AUTH=false
export NODE_OPTIONS="${NODE_OPTIONS:+$NODE_OPTIONS }--dns-result-order=ipv4first"
# The root flake shell already supplies Bun and Node, and D2 diagrams are
# pre-rendered SVGs on content.rawkode.academy (no d2 binary is invoked).
bun run build

test -s dist/server/wrangler.json
test "$(node -p 'require("./.wrangler/deploy/config.json").configPath')" = ../../dist/server/wrangler.json
node_modules/.bin/wrangler deploy --dry-run --outdir "$work/bundle"
test -n "$(find "$work/bundle" -type f \( -name '*.js' -o -name '*.mjs' \) -size +0c -print -quit)"
