#!/usr/bin/env bash
# Build one historical first-party guest from a reviewed source commit. This
# command never contacts a module registry. Run it in a job without credentials.
set -euo pipefail

if [[ $# != 3 || ! "$1" =~ ^[0-9a-f]{40}$ ||
	! "$2" =~ ^tartan\.rawkode\.academy/([a-z][a-z0-9-]*)@v([0-9]+\.[0-9]+\.[0-9]+)$ ]]; then
	echo "usage: scripts/stage-module.sh <full-commit> <module>@vX.Y.Z <new-directory>" >&2
	exit 2
fi
commit="$1"
name="${BASH_REMATCH[1]}"
version="${BASH_REMATCH[2]}"
out="$3"
if [[ -e "$out" || -L "$out" ]]; then
	echo "refusing to replace $out" >&2
	exit 2
fi
if [[ -n "${GITHUB_TOKEN:-}${GH_TOKEN:-}" ]]; then
	echo "build historical guests in a separate job without publication credentials" >&2
	exit 2
fi

root="$(cd "$(dirname "$0")/.." && pwd)"
# Cargo can change code generation when the source path or compiler flags
# change. Keep the archive path stable across builds in this output parent.
# Claim it atomically. Never reuse or clean up another build's directory.
parent="$(cd -- "$(dirname -- "$out")" && pwd -P)"
work="$parent/.tartan-stage-$commit-$name"
mkdir -m 700 -- "$work"
trap 'rm -rf -- "$work"' EXIT
# The guest can depend on host workspace crates. Those crates inherit their
# versions, dependencies and lints from the workspace at the same commit.
git -C "$root" archive "$commit" -- "extensions/$name" sdk wit rust-toolchain.toml \
	Cargo.toml Cargo.lock crates | tar -xf - -C "$work"
crate="$work/extensions/$name"
jq -e --arg id "$name.tartan.rawkode.academy" --arg version "$version" \
	'.id == $id and .version == $version' "$crate/tartan.json" >/dev/null || {
	echo "$commit does not contain $2" >&2
	exit 1
}
cp "$crate/Cargo.lock" "$work/original.lock"
CARGO_TARGET_DIR="$work/target" "$root/scripts/build-extension.sh" "$crate" "$work/module" >/dev/null
cmp "$work/original.lock" "$crate/Cargo.lock"
"${WASM_TOOLS:-wasm-tools}" validate "$work/module/component.wasm"
path="$(sed -n 's/^module: *"\([^"@]*\).*/\1/p' "$work/module/cue.mod/module.cue")"
if [[ "$path@v$version" != "$2" ]]; then
	echo "expected $2, built $path@v$version" >&2
	exit 1
fi
mkdir -- "$out"
cp -R "$work/module/." "$out/"
echo "Staged $2 from $commit in $out"
