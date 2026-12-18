#!/usr/bin/env bash
source ops/common.sh "$1"
confirm
inventory
[[ $(jq -r .boot_type <<<"$server") == normal ]] || die "Expected a normal boot"
schematic=$(cat ".tmp/$id-$vlan-$version.id")
[[ $schematic =~ ^[0-9a-f]{64}$ ]] || die "Invalid image ID"
machine
# The maintenance API is unauthenticated. Require an isolated private route.
[[ ${ISOLATED_MAINTENANCE_IP:-} == "$ip" ]] || die "Confirm isolated maintenance route to $ip"
talosctl apply-config --insecure --nodes "$ip" --endpoints "$ip" --file "$tmp/node.yaml"
