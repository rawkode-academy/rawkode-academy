#!/usr/bin/env bash
# Verify the public manifests this deployment needs, including older versions
# the build at HEAD no longer produces. Use the same source as the forge.
set -euo pipefail

deployment="${1:?usage: scripts/check-module-pins.sh <deployment.cue>}"
# shellcheck source=scripts/module-registry.sh
source "$(dirname "$0")/module-registry.sh"
unset GITHUB_TOKEN
# The forge evaluates one standalone file. Do not inherit the checkout's
# cue.mod, language version or dependency registry when reading it.
pins="$(CUE_REGISTRY=none "${CUE_BIN:-cue}" -C / export - <"$deployment" | jq -er '
	.sources as $sources |
	[.modules[] | select(startswith("tartan.rawkode.academy/"))] |
	if length == 0 then error("deployment has no first-party modules") else .[] end |
	. as $pin |
	(if (test("^tartan[.]rawkode[.]academy/[a-z0-9./_-]+@v[0-9]+[.][0-9]+[.][0-9]+(-[0-9A-Za-z.-]+)?$") | not)
	then error("invalid module pin " + $pin) else split("@") end) as [$path, $tag] |
	($sources | keys | map(. as $prefix |
		select($path == $prefix or ($path | startswith($prefix + "/")))) |
		max_by(length)) as $source |
	if $source == null or ($sources[$source] | type != "string" or length == 0) then error("no module source for " + $pin) else
		[$sources[$source], $path, $tag] | @tsv
	end')"
failed=0
checked=0
while IFS=$'\t' read -r registry path tag; do
	if ! state="$(module_state "$registry" "$path" "$tag")"; then
		echo "Unreadable module $path@$tag" >&2
		failed=$((failed + 1))
	elif [[ "$state" != present ]]; then
		echo "Missing module $path@$tag on $registry" >&2
		failed=$((failed + 1))
	fi
	checked=$((checked + 1))
done <<<"$pins"
echo "Checked $checked first-party module pins in $deployment, $failed unavailable"
[[ "$failed" == 0 ]]
