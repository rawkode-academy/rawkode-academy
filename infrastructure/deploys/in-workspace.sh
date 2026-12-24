#!/bin/sh
# Runs a deploy command in a project of the Bun workspace, on a fresh checkout:
#
#   in-workspace.sh bun x cf deploy
#
# `cuenv ci` doesn't install the workspace itself. On GitHub, generated workflow
# steps did. The lockfile names projects whose package.json cuenv generates, so
# those come first.
set -eu

project=$PWD
root=$(git rev-parse --show-toplevel)

# Neither step deploys, so neither gets the token, and no package may run its
# install scripts.
cd "$root"
env -u CLOUDFLARE_API_TOKEN cuenv sync codegen -A >/dev/null
env -u CLOUDFLARE_API_TOKEN bun install --frozen-lockfile --ignore-scripts --filter "./${project#"$root"/}"

cd "$project"
exec "$@"
