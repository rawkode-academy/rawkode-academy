#!/usr/bin/env bash
# Pull the exact digest anonymously, as the in-cluster source must do.
set -euo pipefail
umask 077
cd "$(dirname "$0")/.."
digest=${1:?Supply the lowercase OCI manifest SHA-256 without a prefix}
[[ $digest =~ ^[a-f0-9]{64}$ && $(flux --version) == 'flux version 2.10.2' ]]
[[ $(python3 -I ops/bundle.py digest "$(git rev-parse HEAD)") == "$digest" ]] || {
  echo 'The approved manifest does not match this checkout.' >&2
  exit 1
}
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
repo=oci://ghcr.io/rawkode-academy/rawkode-academy/cloud-platform
mkdir "$tmp/home" "$tmp/content"
env -i PATH="$PATH" HOME="$tmp/home" timeout 150 flux pull artifact "$repo@sha256:$digest" \
  --output "$tmp/content" >/dev/null
[[ -d $tmp/content && ! -L $tmp/content && -z $(find "$tmp/content" ! -type d ! -type f -print -quit) ]]
diff -qr --no-dereference gitops "$tmp/content" >/dev/null
kubectl kustomize "$tmp/content" | grep '^  name: academy-observer$' >/dev/null
echo "Verified the platform files and observer RBAC at sha256:$digest"
