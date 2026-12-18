#!/usr/bin/env bash
source ops/common.sh "$1"
confirm
inventory
schematic=$(cat ".tmp/$id-$vlan-$version.id")
[[ $schematic =~ ^[0-9a-f]{64}$ ]] || die "Invalid target image ID"
talos_access
talosctl upgrade --image "factory.talos.dev/metal-installer/$schematic:$version" --wait
