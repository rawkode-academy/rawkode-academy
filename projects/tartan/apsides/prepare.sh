#!/usr/bin/env bash
# Writes what program.tsx imports but Git doesn't hold, then locks it all for `aps compile`:
# the custom resources' types, the configuration files in ../gitops, and the image to run.
#
#   TARTAN_REVISION=<commit> ./prepare.sh
set -euo pipefail
cd "$(dirname "$0")"

revision="${TARTAN_REVISION:-latest}"
image="${TARTAN_IMAGE:-ghcr.io/rawkode-academy/tartan:$revision}"

rm -rf .aps
mkdir -p .aps/crds

# Keep these the same as the versions the cluster runs: External Secrets' chart in
# projects/rawkode.cloud/gitops, and the Gateway API in its infrastructure.cue.
aps crds fetch --kind ExternalSecret --version v1 --output .aps/crds/external-secret.ts --url \
	https://raw.githubusercontent.com/external-secrets/external-secrets/v2.15.0/config/crds/bases/external-secrets.io_externalsecrets.yaml
aps crds fetch --kind HTTPRoute --version v1 --output .aps/crds/http-route.ts --url \
	https://raw.githubusercontent.com/kubernetes-sigs/gateway-api/v1.6.3/config/crd/experimental/gateway.networking.k8s.io_httproutes.yaml

jq -rn --arg image "$image" --arg revision "$revision" \
	'"export const image = \($image | tojson);\nexport const revision = \($revision | tojson);"' >.aps/release.ts

files=(rehearsal.cue engine-backup.sh engine-restore.sh collector-config.yaml)
for file in "${files[@]}"; do jq -Rs --arg name "$file" '{($name): .}' "../gitops/$file"; done |
	jq -rs '"export const files = \(add | tojson) as const;"' >.aps/files.ts

modules=()
for module in .aps/*.ts .aps/crds/*.ts config.ts shared.ts collector.tsx engine.tsx forge.tsx; do
	modules+=("$module")
done
aps lock --source program.tsx --modules "$(IFS=,; echo "${modules[*]}")"
