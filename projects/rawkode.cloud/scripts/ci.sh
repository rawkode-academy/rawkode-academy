#!/usr/bin/env bash
# Secretless validation for Rawkode Cloud: identity tests, Kustomize renders
# and local Warpgate checks against a clean export of HEAD.
set -euo pipefail
umask 077

fail() { echo "$1" >&2; exit 1; }
root=$(git rev-parse --show-toplevel)
cd "$root"
revision=$(git rev-parse --verify 'HEAD^{commit}')
project=projects/rawkode.cloud
identity=projects/rawkode.academy/identity
tools=(nixpkgs#unzip nixpkgs#kubectl nixpkgs#yq-go nixpkgs#openssl)

git diff --quiet HEAD -- || fail 'Expected an unmodified checkout'

# Full sync verifies provider archives and executables against the read-only
# provider cache mounted on hosted Tartan runners.
export TF_PLUGIN_CACHE_DIR=/opt/tartan-cache/providers
[[ -d $TF_PLUGIN_CACHE_DIR/registry.terraform.io && ! -w $TF_PLUGIN_CACHE_DIR ]] ||
	fail 'Missing read-only provider cache'
cuenv sync -A >/dev/null
git diff --quiet HEAD -- "$project/gitops" || fail 'Sync changed the reviewed manifests'

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
# Export only committed test inputs. Never include kubeconfig, environment
# files, repository config, local state or provider caches.
git archive "$revision" -- package.json bun.lock projects/rawkode.dev/patches \
	"$identity"/{package.json,migrations,src} "$project"/{gitops,scripts/warpgate-check.sh} |
	tar -xC "$work"
[[ -z $(find "$work" -type l -print -quit) ]] || fail 'Unexpected symlink in test inputs'

nix shell --inputs-from . "${tools[@]}" --command \
	bash "$project/scripts/ci-checks.sh" "$work"
