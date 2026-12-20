#!/usr/bin/env bash
# Rebuilds a Dern release from source and checks it matches what was
# published, bit for bit.
#
# Usage: scripts/verify-release.sh <tag> [published.nar-hash]
#
# Checks out <tag> in a temporary worktree, builds `.#dern` with Nix and
# compares the NAR hash with the release's `dern-x86_64-linux.nar-hash`
# (downloaded with `gh release download` unless given as a file). Needs Nix
# with flakes, git and, without the second argument, the gh CLI.
set -euo pipefail

tag="${1:?usage: scripts/verify-release.sh <tag> [published.nar-hash]}"
published_file="${2:-}"
repo_root="$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
work="$(mktemp -d)"
trap 'git -C "$repo_root" worktree remove --force "$work/src" >/dev/null 2>&1 || true; rm -rf "$work"' EXIT

if [[ -z "$published_file" ]]; then
	gh release download "$tag" --repo rawkode-academy/rawkode-academy \
		--pattern dern-x86_64-linux.nar-hash --dir "$work"
	published_file="$work/dern-x86_64-linux.nar-hash"
fi
read -r published_hash published_path <"$published_file"

git -C "$repo_root" fetch --quiet origin "refs/tags/$tag:refs/tags/$tag"
git -C "$repo_root" worktree add --quiet --detach "$work/src" "$tag"
cd "$work/src/projects/dern"
nix build .#dern --no-link
local_path="$(nix path-info .#dern)"
local_hash="$(nix path-info --json .#dern | jq -r '.[].narHash // .[0].narHash')"

echo "published: $published_hash $published_path"
echo "local:     $local_hash $local_path"
if [[ "$local_hash" != "$published_hash" || "$local_path" != "$published_path" ]]; then
	echo "MISMATCH: this build differs from the published release" >&2
	exit 1
fi
echo "OK: the published release matches a build from source"
