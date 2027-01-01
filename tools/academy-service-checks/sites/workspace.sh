#!/usr/bin/env bash
# cuenv can visit a shared non-hermetic setup once per selected task.
# Only reuse it inside the same checkout after the complete install succeeded.
set -euo pipefail
revision=$(git rev-parse --verify HEAD)
stamp=node_modules/.cache/site-checks
installed() {
	[[ -f node_modules/@types/node/index.d.ts &&
		-x packages/design-system/node_modules/.bin/panda &&
		-x projects/klustered.dev/node_modules/.bin/astro &&
		-x projects/rawkode.dev/node_modules/.bin/astro &&
		-x projects/rawkode.dev/node_modules/.bin/wrangler &&
		-d projects/rawkode.dev/node_modules/@alteran-social/astro/migrations &&
		-x projects/rawkode.news/node_modules/.bin/astro &&
		-x projects/rawkode.studio/node_modules/.bin/astro &&
		-x projects/rawkode.studio/node_modules/.bin/wrangler &&
		-x projects/rawkode.academy/website/node_modules/.bin/astro &&
		-x projects/rawkode.academy/website/node_modules/.bin/wrangler ]]
}
if [[ $(cat "$stamp" 2>/dev/null || true) == "$revision" ]] && installed; then
	exit 0
fi
# A failed repair must invalidate a previous success for the same commit.
if [[ -f "$stamp" ]]; then
	: >"$stamp"
fi
# Studio tests import the Node types from the root workspace.
filters=(--filter=rawkodeacademy)
for project do
	filters+=("--filter=./$project")
done
cuenv sync codegen -A >/dev/null
bun install --frozen-lockfile --ignore-scripts "${filters[@]}"
installed || { echo "Site workspace is incomplete" >&2; exit 1; }
mkdir -p node_modules/.cache
printf '%s\n' "$revision" >"$stamp"
