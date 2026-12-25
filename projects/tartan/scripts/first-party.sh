#!/usr/bin/env bash
# Source from a module build. Include only first-party extension packages.
# Test fixtures have a different namespace and never go to a registry.
tartan_extensions=()
collect_tartan_extensions() {
	local manifest dir name id
	for manifest in "$1"/extensions/*/tartan.json; do
		dir="${manifest%/*}"
		name="${dir##*/}"
		id="$(jq -er '.id' "$manifest")"
		if [[ "$id" == "$name.tartan.rawkode.academy" ]]; then
			tartan_extensions+=("$name")
		fi
	done
}
collect_tartan_extensions "$root"
