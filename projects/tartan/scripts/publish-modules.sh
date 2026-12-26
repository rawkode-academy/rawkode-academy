#!/usr/bin/env bash
# Publishes the current types and first-party guest modules built by
# scripts/build-extension.sh. A deployment can list older versions too, so run
# check-module-pins.sh before rollout. Each goes to <registry>/<module path>, tagged with its version
# (types: TYPES_VERSION; an extension: its tartan.json's), and a version the registry already
# holds is left as it is, so a module version, once published, never changes.
#
#   scripts/publish-modules.sh ghcr.io/rawkode-academy/tartan/modules
#
# A forge copies them from there with `sources: "tartan.rawkode.academy": "<registry>"`.
# Credentials come from the Docker configuration, as `docker login` writes it; the check for an
# existing version uses GITHUB_TOKEN for GHCR. Needs what scripts/build-extension.sh needs, curl
# and cue (CUE_BIN).
set -euo pipefail

registry="${1:?usage: scripts/publish-modules.sh <registry>}"
root="$(cd "$(dirname "$0")/.." && pwd)"
cue="${CUE_BIN:-cue}"
types_version="${TYPES_VERSION:-v0.2.1}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cue_registry="$registry"
# A registry on this machine, such as one for testing, is plain HTTP.
case "$registry" in
localhost:* | 127.0.0.1:*) cue_registry="$registry+insecure" ;;
esac
export CUE_REGISTRY="tartan.rawkode.academy=$cue_registry"

# shellcheck source=scripts/module-registry.sh
source "$root/scripts/module-registry.sh"

publish() {
	local dir="$1" version="$2" path state
	path="$(sed -n 's/^module: *"\([^"@]*\).*/\1/p' "$dir/cue.mod/module.cue")"
	state="$(module_state "$registry" "$path" "$version")" || {
		echo "Refusing to publish $path@$version without a registry check" >&2
		return 1
	}
	if [[ "$state" == present ]]; then
		echo "$path@$version is already published"
	elif [[ "$state" == missing ]]; then
		(cd "$dir" && "$cue" mod publish "$version")
		echo "$path@$version published to $registry"
	else
		echo "Unexpected registry result for $path@$version" >&2
		return 1
	fi
}

publish "$root/cue/types" "$types_version"
# shellcheck source=scripts/first-party.sh
source "$root/scripts/first-party.sh"
for extension in "${tartan_extensions[@]}"; do
	"$root/scripts/build-extension.sh" "$root/extensions/$extension" "$work/$extension" >/dev/null
	publish "$work/$extension" "v$(jq -r .version "$work/$extension/tartan.json")"
done
