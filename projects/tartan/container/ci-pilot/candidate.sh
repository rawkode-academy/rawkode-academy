#!/usr/bin/env bash
# Run via the trusted manual pilot pipeline. This never sets latest or
# changes the runner pin. The forge promotes successful, current attempts.
set -euo pipefail
umask 077

fail() { printf '%s\n' "$1" >&2; exit 1; }
cd "$(git rev-parse --show-toplevel)"
revision=$(git rev-parse --verify 'HEAD^{commit}')
[[ $revision =~ ^[0-9a-f]{40}$ && ${TARTAN_CI_REVISION:-} == "$revision" ]] ||
  fail 'Pilot revision differs from the attempt checkout'
# Do not accept arbitrary image names, tags or BuildKit options as input.
[[ ${TARTAN_CI_IMAGE_PREFIX:-} =~ ^code\.rawkode\.dev/rawkode-academy/monorepo/ci/att_[a-z0-9]+$ ]] ||
  fail 'Pilot requires this repository’s Tartan quarantine'
[[ -n ${DOCKER_CONFIG:-} && -f $DOCKER_CONFIG/config.json ]] ||
  fail 'Missing attempt registry grant'
git diff --quiet HEAD -- || fail 'Pilot requires a clean checkout'

tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
context="$tmp/context"
mkdir "$context"
# Only the Dockerfile and the committed files it reads. Never pass the
# checkout, local codegen, Git config, package caches or the Docker login.
pilot=projects/tartan/container/ci-pilot
git archive "$revision" -- "$pilot/Dockerfile" \
  projects/tartan/{Cargo.toml,Cargo.lock,rust-toolchain.toml,crates,flake.nix,flake.lock} \
  projects/tartan/docs/{package.json,package-lock.json} | tar -xC "$context"
# The provider lock and the module it belongs to come from a named commit of
# the Academy monorepo, so this works from a repository of Tartan's own too.
[[ ${TARTAN_MONOREPO_COMMIT:-} =~ ^[0-9a-f]{40}$ ]] ||
  fail 'TARTAN_MONOREPO_COMMIT must be a full commit'
source="$tmp/source" monorepo="$tmp/monorepo"
url=${TARTAN_MONOREPO_URL:-https://code.rawkode.dev/rawkode-academy/monorepo.git}
git init -q --bare "$source"
git -C "$source" fetch -q --depth 1 --filter=blob:none "$url" "$TARTAN_MONOREPO_COMMIT"
git -C "$source" remote add origin "$url"
mkdir -p "$monorepo/cue.mod"
for file in cue.mod/module.cue cuenv.lock env.cue; do
  git -C "$source" show "$TARTAN_MONOREPO_COMMIT:$file" >"$monorepo/$file"
done
if [[ -n $(find "$context" -type l -print -quit) ]]; then
  fail 'Unexpected symlink in pilot build inputs'
fi
# Rootless BuildKit runs as the attempt user on the disposable VM.
export XDG_RUNTIME_DIR="$tmp/runtime"
mkdir "$XDG_RUNTIME_DIR"
USER=$(id -un)
export USER
export BUILDKITD_FLAGS=--oci-worker-no-process-sandbox
buildctl-daemonless.sh build \
  --frontend dockerfile.v0 \
  --local "context=$context" --local "dockerfile=$context/$pilot" \
  --local "monorepo=$monorepo" --opt context:monorepo=local:monorepo \
  --opt platform=linux/amd64 \
  --opt "label:org.opencontainers.image.source=https://code.rawkode.dev/rawkode-academy/monorepo" \
  --opt "label:org.opencontainers.image.revision=$revision" \
  --output "type=image,name=$TARTAN_CI_IMAGE_PREFIX/tartan/ci-pilot:$revision,push=true,annotation-manifest.org.opencontainers.image.revision=$revision"
