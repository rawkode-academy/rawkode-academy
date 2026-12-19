#!/usr/bin/env bash
# Offline, disposable layouts only. No registry or user credentials.
set -euo pipefail
umask 077
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
bundle() { python3 -I ops/bundle.py "$@"; }
refuse() { if bundle "$@" >"$work/error" 2>&1; then exit 1; fi; }
commit=$(git rev-parse HEAD)
digest=$(bundle build "$commit" "$work/first")
[[ $digest =~ ^[a-f0-9]{64}$ ]]
[[ $(bundle build "$commit" "$work/second") == "$digest" ]]
diff -qr --no-dereference "$work/first" "$work/second"
bundle check "$commit" "$work/first" "$digest" >/dev/null
refuse check "$(printf '0%.0s' {1..40})" "$work/first" "$digest"
refuse check "$commit" "$work/first" "$(printf '0%.0s' {1..64})"
refuse build "$commit" "$work/first"
cd "$work/first"
jq -e --arg digest "sha256:$digest" '.manifests|length==1 and .[0].digest==$digest' index.json >/dev/null
manifest=blobs/sha256/$digest
printf '%s  %s\n' "$digest" "$manifest" | sha256sum --check --status
jq -e --arg sha "$commit" '
  .annotations["org.opencontainers.image.revision"]==$sha and (.layers|length)==1 and
  .layers[0].mediaType=="application/vnd.cncf.flux.content.v1.tar+gzip"' "$manifest" >/dev/null
layer=$(jq -er '.layers[0].digest | split(":")[1]' "$manifest")
printf '%s  blobs/sha256/%s\n' "$layer" "$layer" | sha256sum --check --status
tar -tzf "blobs/sha256/$layer" >"$work/list"
printf '%s\n' academy.yaml external-secrets.yaml kustomization.yaml | cmp - "$work/list"
cd - >/dev/null
for file in "$work/second/index.json" "$work/second/blobs/sha256/"*; do
  printf X >>"$file"
  refuse check "$commit" "$work/second" "$digest"
  relative=${file#"$work/second/"}
  cp "$work/first/$relative" "$file"
done
ln -s "$work/first/index.json" "$work/second/unexpected"
refuse check "$commit" "$work/second" "$digest"
echo "Offline platform bundle $commit sha256:$digest. Reproducible and rejected wrong SHA, digest, damaged blobs and extra files."
