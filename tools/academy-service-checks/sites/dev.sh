#!/usr/bin/env bash
set -euo pipefail
root=$(git rev-parse --show-toplevel)
[[ "$PWD" = "$root/projects/rawkode.dev" ]]
for key in CUENV_ENVIRONMENT CLOUDFLARE_API_TOKEN CLOUDFLARE_API_KEY CF_API_TOKEN CF_API_KEY OP_SERVICE_ACCOUNT_TOKEN INFISICAL_AUTH_JWT TARTAN_ID_TOKEN_SECRET; do
	if [[ -n ${!key:-} ]]; then
		echo "Site checks must run outside deployment environments" >&2
		exit 1
	fi
done

# The build regenerates tracked public/og.png. Keep the checkout untouched
# and require the generated image to appear in the client assets.
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir -m 700 "$work"/{site,home,config}
export HOME="$work/home" XDG_CONFIG_HOME="$work/config" WRANGLER_LOG_PATH="$work/wrangler.log"
export WRANGLER_LOAD_DOT_ENV=false CLOUDFLARE_LOAD_DEV_VARS_FROM_DOT_ENV=false
tar --exclude='public/og.png' --exclude='.env*' --exclude='.dev.vars*' --exclude='*.env' -cf - \
	astro.config.mjs package.json panda.config.ts postcss.config.cjs public scripts src tsconfig.json \
	wrangler.jsonc wrangler.preview-migrations.jsonc | tar -C "$work/site" -xf -
ln -s "$PWD/node_modules" "$work/site/node_modules"
cd "$work/site"
test ! -e public/og.png
# Sharp loads libstdc++ through Bun. The Linux pilot has Node's pinned
# library, but no system copy or default fonts for SVG text.
if [[ $(uname -s) = Linux ]]; then
	cxx=$(node -p 'process.report.getReport().sharedObjects.find(p => p.endsWith("/libstdc++.so.6")) ?? ""')
	if [[ -n $cxx ]]; then
		export LD_LIBRARY_PATH="${cxx%/*}${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
	fi
fi
mkdir "$work/fonts"
cp "$root/projects/rawkode.academy/mobile/assets/fonts/RedHatText.ttf" "$work/fonts/"
export FONTCONFIG_FILE="$work/fonts.conf"
printf '%s\n' '<fontconfig><dir prefix="relative">fonts</dir><cachedir prefix="xdg">fontconfig</cachedir></fontconfig>' >"$FONTCONFIG_FILE"

bun "$root/tools/academy-service-checks/sites/dev.ts"
# Astro starts Vite on localhost, then fetches its prerender routes.
# Resolve both sides to IPv4 on runners without an external IPv6 address.
export NODE_OPTIONS="${NODE_OPTIONS:+$NODE_OPTIONS }--dns-result-order=ipv4first"
bun run build
test -s public/og.png
cmp public/og.png dist/client/og.png
test -s dist/server/wrangler.json
# As in scripts/plan.sh, let Wrangler follow Vite's deploy redirect.
# Passing the generated file as user config rejects its adapter defaults.
test "$(node -p 'require("./.wrangler/deploy/config.json").configPath')" = ../../dist/server/wrangler.json
node_modules/.bin/wrangler deploy --dry-run --outdir "$work/bundle"
test -n "$(find "$work/bundle" -type f \( -name '*.js' -o -name '*.mjs' \) -size +0c -print -quit)"
