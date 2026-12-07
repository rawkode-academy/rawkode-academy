#!/usr/bin/env bash
# Builds the first-party extensions and the fixture and transpiles each component into the
# JavaScript and core WebAssembly modules the in-browser sandbox runs (src/lib/sandbox/ext/),
# with jco. The sandbox then runs the real extensions, not stand-ins for them.
#
#   web/scripts/sandbox-extensions.sh
#
# Needs what scripts/build-extension.sh needs (cargo with wasm32-unknown-unknown, jq,
# wasm-tools or WASM_TOOLS) and npm. Run it again whenever an extension changes.
set -euo pipefail

web="$(cd "$(dirname "$0")/.." && pwd)"
root="$(cd "$web/.." && pwd)"
out="$web/src/lib/sandbox/ext"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# jco's transpiler is a large package the web build does not need; it is installed only here.
npm install --silent --no-save --prefix "$work/jco" @bytecodealliance/jco-transpile@0.25.0 >/dev/null

rm -rf "$out"
mkdir -p "$out"
for extension in issues kanban fixture; do
	"$root/scripts/build-extension.sh" "$root/extensions/$extension" "$work/$extension"
	node "$web/scripts/transpile-extension.mjs" "$work/jco" "$work/$extension" "$out/$extension" "$extension"
done
