#!/bin/bash
set -euo pipefail
cd "$(dirname -- "$0")"
source ./offline-cuenv.sh
temp=$(mktemp -d)
trap 'rm -rf -- "$temp"' EXIT

reject() {
  if "$@" >/dev/null 2>&1; then
    echo 'Unexpected offline recovery success' >&2
    exit 1
  fi
}

args=(ci --pipeline rehearsal --path tools/tartan-recovery --context-file /run/tartan-control/context.json --report-fd 3)
drill_arguments "${args[@]}"
reject drill_arguments "${args[@]}" --all
reject drill_arguments "${args[@]:0:8}" 2
reject drill_arguments ci --pipeline default "${args[@]:3}"
reject drill_arguments "${args[@]:0:4}" infrastructure/dns "${args[@]:5}"
reject drill_arguments "${args[@]:0:6}" relative/context.json "${args[@]:7}"

mkdir "$temp/source"
digest() { printf '%s' "$1" | sha256sum | cut -d' ' -f1; }
archive=$(digest zip)
module=$(digest mod)
printf 'zip' >"$temp/source/$archive"
printf 'mod' >"$temp/source/$module"
seed_schema "$temp/source" "$temp/cache" "$archive" "$module"
target="$temp/cache/mod/download/github.com/cuenv/cuenv/@v"
cmp "$temp/source/$archive" "$target/v0.92.0.zip"
cmp "$temp/source/$module" "$target/v0.92.0.mod"
reject seed_schema "$temp/source" "$temp/cache" "$archive" "$module"
printf 'bad' >"$temp/source/$module"
reject seed_schema "$temp/source" "$temp/mismatch" "$archive" "$module"
test ! -e "$temp/mismatch"
mv "$temp/source/$module" "$temp/original"
printf 'mod' >"$temp/original"
ln -s "$temp/original" "$temp/source/$module"
reject seed_schema "$temp/source" "$temp/link" "$archive" "$module"
reject seed_schema "$temp/source" "$temp/absent" "$(digest unknown)" "$module"
test ! -e "$temp/link" && test ! -e "$temp/absent"
echo 'Offline invocation and CUE schema checks passed'
