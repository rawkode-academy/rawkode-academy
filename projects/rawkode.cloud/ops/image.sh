#!/usr/bin/env bash
source ops/common.sh "$1"
inventory
# The only submitted fields are the public extensions, bootloader and kernel args.
cue export ./render -t slot="$slot" -t vlan="$vlan" -e schematic --out yaml >"$tmp/schematic.yaml"
schematic=$(curl -fsS --max-time 60 -H 'Content-Type: application/yaml' --data-binary @"$tmp/schematic.yaml" \
  https://factory.talos.dev/schematics | jq -er '.id | select(test("^[0-9a-f]{64}$"))')
artifact=".tmp/$id-$vlan-$version"
mkdir -p .tmp
curl -fSL --retry 2 "https://factory.talos.dev/image/$schematic/$version/metal-amd64.raw.zst" -o "$tmp/image"
zstd -t "$tmp/image"
mv "$tmp/image" "$artifact.zst"
printf '%s\n' "$schematic" >"$artifact.id"
sha256sum "$artifact.zst" | tee "$artifact.sha256"
