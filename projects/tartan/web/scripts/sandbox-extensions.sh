#!/usr/bin/env bash
# Builds the first-party extensions and the fixture and transpiles each component into the
# JavaScript and core WebAssembly modules the in-browser sandbox runs (src/lib/sandbox/ext/),
# with jco. The sandbox then runs the real extensions, not stand-ins for them.
#
#   web/scripts/sandbox-extensions.sh
#
# The output is generated, not committed: run this before `npm run dev`, `npm test` or a build
# that should carry the sandbox's extensions, and again whenever an extension changes.
#
# Needs what scripts/build-extension.sh needs (cargo with wasm32-unknown-unknown, jq,
# wasm-tools or WASM_TOOLS) and npm. With TARTAN_EXTENSION_PACKAGES set to a directory holding
# already built packages (<dir>/issues, <dir>/kanban, <dir>/openspec and <dir>/fixture, each a module directory
# from scripts/build-extension.sh, or one pulled from the registry the modules are published
# to), it builds nothing and only transpiles them, so it needs only npm.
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
for extension in issues kanban openspec fixture; do
	if [[ -n "${TARTAN_EXTENSION_PACKAGES:-}" ]]; then
		package="$TARTAN_EXTENSION_PACKAGES/$extension"
		[[ -f "$package/component.wasm" ]] || { echo "$package/component.wasm is missing" >&2; exit 1; }
	else
		package="$work/$extension"
		"$root/scripts/build-extension.sh" "$root/extensions/$extension" "$package"
	fi
	node "$web/scripts/transpile-extension.mjs" "$work/jco" "$package" "$out/$extension" "$extension"
done
