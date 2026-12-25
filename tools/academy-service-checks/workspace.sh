#!/bin/sh
# cuenv 0.94 can visit non-hermetic dependencies once per selected task.
# Only reuse a successful install from this checkout of this revision.
set -eu
revision=$(git rev-parse --verify HEAD)
stamp=node_modules/.cache/academy-service-checks
ready=true
for project do
  if ! test -x "$project/node_modules/.bin/cf"; then
    ready=false
  fi
  set -- "$@" "--filter=./$project"
  shift
done
if "$ready" && test "$(cat "$stamp" 2>/dev/null || true)" = "$revision"; then
  exit 0
fi
cuenv sync codegen -A >/dev/null
bun install --frozen-lockfile --ignore-scripts "$@"
mkdir -p node_modules/.cache
printf '%s\n' "$revision" >"$stamp"
