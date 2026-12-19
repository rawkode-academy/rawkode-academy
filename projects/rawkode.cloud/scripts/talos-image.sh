#!/usr/bin/env bash
set -euo pipefail

TALOS_VERSION="v1.13.14"
SCHEMATIC="ce4c980550dd2ab1b17bbf2b08801c7eb59418eafe8f279833297925d67c7515"
SELECTOR="talos=${TALOS_VERSION},arch=x86"
IMAGE_URL="https://factory.talos.dev/image/${SCHEMATIC}/${TALOS_VERSION}/hcloud-amd64.raw.xz"

: "${HCLOUD_TOKEN:?Set HCLOUD_TOKEN (resolved from op://Employee/Hetzner/api-token)}"

for tool in curl jq; do
  command -v "$tool" >/dev/null || { echo "Missing required tool: $tool" >&2; exit 1; }
done

existing="$(curl -fsSL \
  -H "Authorization: Bearer ${HCLOUD_TOKEN}" \
  --get \
  --data-urlencode "type=snapshot" \
  --data-urlencode "label_selector=${SELECTOR}" \
  https://api.hetzner.cloud/v1/images | jq -r '.images | sort_by(.created) | last | .id // empty')"

if [[ -n "$existing" ]]; then
  echo "Talos ${TALOS_VERSION} snapshot already exists: id=${existing} (selector: ${SELECTOR})"
  exit 0
fi

upload_args=(
  upload
  --image-url "${IMAGE_URL}"
  --architecture x86
  --compression xz
  --labels "${SELECTOR}"
  --description "Talos ${TALOS_VERSION} (${SCHEMATIC})"
)

if command -v hcloud-upload-image >/dev/null; then
  hcloud-upload-image "${upload_args[@]}"
elif command -v go >/dev/null; then
  go run github.com/apricote/hcloud-upload-image@v1.5.0 "${upload_args[@]}"
else
  echo "Neither hcloud-upload-image nor go is installed on PATH." >&2
  exit 1
fi
