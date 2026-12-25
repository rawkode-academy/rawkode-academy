#!/usr/bin/env bash
# Publishes the first-party CUE modules a forge's deployment lists (`modules`, see Deploying):
# tartan.rawkode.academy/types, then Issues, Kanban, OpenSpec, Decisions (adr), Reviews, Delivery and Cuenv Build with their packages inside, built by
# scripts/build-extension.sh. Each goes to <registry>/<module path>, tagged with its version
# (types: TYPES_VERSION; an extension: its tartan.json's), and a version the registry already
# holds is left as it is, so a module version, once published, never changes.
#
#   scripts/publish-modules.sh ghcr.io/rawkode-academy/tartan/modules
#
# A forge copies them from there with `sources: "tartan.rawkode.academy": "<registry>"`.
# Credentials come from the Docker configuration, as `docker login` writes it; the check for an
# existing version uses GITHUB_TOKEN when set. Needs what scripts/build-extension.sh needs, curl
# and cue (CUE_BIN).
set -euo pipefail

registry="${1:?usage: scripts/publish-modules.sh <registry>}"
root="$(cd "$(dirname "$0")/.." && pwd)"
cue="${CUE_BIN:-cue}"
types_version="${TYPES_VERSION:-v0.2.1}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
scheme=https
cue_registry="$registry"
# A registry on this machine, such as one for testing, is plain HTTP.
case "$registry" in
localhost:* | 127.0.0.1:*) scheme=http cue_registry="$registry+insecure" ;;
esac
export CUE_REGISTRY="tartan.rawkode.academy=$cue_registry"

# Whether the registry has version $2 of module path $1.
published() {
	local host="${registry%%/*}" repository="${registry#*/}/$1" auth=()
	if [[ -n "${GITHUB_TOKEN:-}" && "$scheme" == https ]]; then
		local token
		token="$(curl -fsS -u "token:$GITHUB_TOKEN" \
			"$scheme://$host/token?scope=repository:$repository:pull" | jq -r .token)"
		auth=(-H "authorization: Bearer $token")
	fi
	local status
	status="$(curl -sS -o /dev/null -w '%{http_code}' "${auth[@]}" \
		-H 'accept: application/vnd.oci.image.manifest.v1+json' \
		"$scheme://$host/v2/$repository/manifests/$2")"
	[[ "$status" == 200 ]]
}

publish() {
	local dir="$1" version="$2" path
	path="$(sed -n 's/^module: *"\([^"@]*\).*/\1/p' "$dir/cue.mod/module.cue")"
	if published "$path" "$version"; then
		echo "$path@$version is already published"
	else
		(cd "$dir" && "$cue" mod publish "$version")
		echo "$path@$version published to $registry"
	fi
}

publish "$root/cue/types" "$types_version"
# shellcheck source=scripts/first-party.sh
source "$root/scripts/first-party.sh"
for extension in "${tartan_extensions[@]}"; do
	"$root/scripts/build-extension.sh" "$root/extensions/$extension" "$work/$extension" >/dev/null
	publish "$work/$extension" "v$(jq -r .version "$work/$extension/tartan.json")"
done
