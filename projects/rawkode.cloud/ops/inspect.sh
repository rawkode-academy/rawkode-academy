#!/usr/bin/env bash
source ops/common.sh "$1"
inventory
printf '%s  server=%s  IP=%s  VLAN=%s\n' "$name" "$id" "$ip" "$vlan"
cue export ./render -t slot="$slot" -t vlan="$vlan" -e patch --out text
