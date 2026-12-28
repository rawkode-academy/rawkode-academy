#!/usr/bin/env bash
# Runs the `test` stage of an image's Dockerfile and pushes the image if that works. Only on Tartan CI,
# which publishes what a passing run pushed: see "Images from CI" in projects/tartan/docs.
set -euo pipefail

: "${TARTAN_CI_IMAGE_PREFIX:?runs only on Tartan CI}" "${TARTAN_CI_REVISION:?runs only on Tartan CI}"
folder="${1:?usage: publish-image.sh FOLDER NAME}"
name="${2:?usage: publish-image.sh FOLDER NAME}"
cd "$(dirname "$0")/../$folder"

# What BuildKit needs to run without root (projects/tartan/env.cue).
export XDG_RUNTIME_DIR="$HOME/.run" BUILDKITD_FLAGS="--oci-worker-no-process-sandbox"
mkdir -p "$XDG_RUNTIME_DIR"
USER="$(id -un)"
export USER

build() {
	buildctl-daemonless.sh build --progress plain --frontend dockerfile.v0 \
		--local context=. --local dockerfile=. --opt platform=linux/amd64 "$@"
}

build --opt target=test
# From the cache of the build above, so this is the image that was tested.
result="$(mktemp)"
build --metadata-file "$result" --output "type=image,name=$TARTAN_CI_IMAGE_PREFIX/$name:$TARTAN_CI_REVISION,push=true,annotation-manifest.org.opencontainers.image.revision=$TARTAN_CI_REVISION"
echo "$name $(grep -oE '"containerimage.digest": *"sha256:[0-9a-f]{64}"' "$result")"
