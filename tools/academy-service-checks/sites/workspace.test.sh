#!/usr/bin/env bash
# Exercise the exact workspace entry point without installing dependencies.
set -euo pipefail
setup="$(cd "$(dirname "$0")" && pwd)/workspace.sh"
dir="$(mktemp -d)"
trap 'rm -rf -- "$dir"' EXIT
cd "$dir"
git init -q
git -c user.name=Fixture -c user.email=test@example.invalid commit -qm 'test: initial revision' --allow-empty
mkdir bin
cat >bin/cuenv <<'CUE'
#!/bin/sh
test "$*" = "sync codegen -A"
CUE
cat >bin/bun <<'BUN'
#!/bin/sh
set -eu
test "$*" = "install --frozen-lockfile --ignore-scripts --filter=rawkodeacademy --filter=./packages/design-system --filter=./projects/rawkode.dev --filter=./projects/klustered.dev --filter=./projects/rawkode.studio --filter=./projects/rawkode.academy/website"
echo install >>calls
mkdir -p projects/rawkode.dev/node_modules/@alteran-social/astro/migrations
for f in node_modules/@types/node/index.d.ts packages/design-system/node_modules/.bin/panda \
    projects/rawkode.dev/node_modules/.bin/astro projects/rawkode.dev/node_modules/.bin/wrangler \
    projects/klustered.dev/node_modules/.bin/astro \
    projects/rawkode.studio/node_modules/.bin/astro projects/rawkode.studio/node_modules/.bin/wrangler \
    projects/rawkode.academy/website/node_modules/.bin/astro projects/rawkode.academy/website/node_modules/.bin/wrangler; do
  mkdir -p "$(dirname "$f")"
  touch "$f"
  chmod +x "$f"
done
exit "${FAIL:-0}"
BUN
chmod +x bin/*
export PATH="$dir/bin:$PATH"
run() {
  bash "$setup" packages/design-system projects/rawkode.dev projects/klustered.dev projects/rawkode.studio projects/rawkode.academy/website
}
run
run
test "$(wc -l <calls)" = 1
rm projects/rawkode.studio/node_modules/.bin/wrangler
# Even if an incomplete install accidentally writes the missing binary, the
# next task must not reuse the old success stamp.
if FAIL=1 run; then exit 1; fi
run
test "$(wc -l <calls)" = 3
git -c user.name=Fixture -c user.email=test@example.invalid commit -qm 'test: new revision' --allow-empty
run
test "$(wc -l <calls)" = 4
rmdir projects/rawkode.dev/node_modules/@alteran-social/astro/migrations
run
test "$(wc -l <calls)" = 5
rm projects/rawkode.academy/website/node_modules/.bin/astro
run
test "$(wc -l <calls)" = 6
echo 'Frozen site workspace and failed repair recovery passed'
