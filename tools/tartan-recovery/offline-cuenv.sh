#!/bin/bash
# Only for the disconnected recovery exercise. Install a reviewed copy
# outside the checkout. Never use this as a general runner entry point.
set -euo pipefail
umask 077

verified() {
  local file=$1 digest=$2 actual
  [[ -f $file && ! -L $file && $digest =~ ^[0-9a-f]{64}$ ]] || return 1
  actual=$(sha256sum -- "$file") || return 1
  [[ ${actual%% *} == "$digest" ]]
}

seed_schema() {
  local source=$1 cache=$2 archive=$3 module=$4
  local path="$cache/mod/download/github.com/cuenv/cuenv/@v"
  # Copy only the two public blobs. Let CUE perform its normal extraction.
  verified "$source/$archive" "$archive" || return 1
  verified "$source/$module" "$module" || return 1
  mkdir -m 700 -- "$cache" || return 1
  mkdir -p -- "$path" || return 1
  cp -- "$source/$archive" "$path/v0.92.0.zip" || return 1
  cp -- "$source/$module" "$path/v0.92.0.mod" || return 1
  verified "$path/v0.92.0.zip" "$archive" || return 1
  verified "$path/v0.92.0.mod" "$module"
}

drill_arguments() {
  [[ $# == 9 && $1 == ci && $2 == --pipeline && $3 == rehearsal &&
     $4 == --path && $5 == tools/tartan-recovery &&
     $6 == --context-file && $7 == /*/context.json &&
     $8 == --report-fd && $9 =~ ^([3-9]|[1-9][0-9]+)$ ]]
}

offline_cuenv() {
  drill_arguments "$@" || return 1
  PATH=/nix/var/nix/profiles/default/bin:/usr/local/bin:/usr/bin:/bin
  export PATH
  [[ $(id -u) == 1000 && $(id -g) == 1000 && ! -L $7 &&
     $(stat -c '%u:%g %a' -- "$7") == '0:0 444' ]] || return 1
  [[ -z ${DOCKER_CONFIG:-} && -z ${TARTAN_CI_IMAGE_PREFIX:-} &&
     -z ${GITHUB_TOKEN:-} && -z ${CLOUDFLARE_API_TOKEN:-} ]] || return 1
  local bin=/usr/local/bin/cuenv seed
  verified "$bin" 8549fb657a87e4f661c5b3cf926e778b77380c7b8ca55fbb9574d605e6a2fc83 || return 1
  seed=$(dirname -- "${BASH_SOURCE[0]}")
  [[ $seed == /* && $XDG_CACHE_HOME == /* ]] || return 1
  local cache="$XDG_CACHE_HOME/cue"
  seed_schema "$seed/blobs/sha256" "$cache" \
    5caf1d36bfafe7e3d6de2948e708f19c1a5714f766718dcae027b08aa3d4f43f \
    77706f46e39a8ece29c2891653131fa6643a964119f4b11aba89da0e4768cbe6 || return 1
  # No inherited identity, registry grant or alternate registry settings.
  exec env -i PATH="$PATH" \
    HOME="$HOME" TMPDIR="$TMPDIR" CUENV_STATE_DIR="$CUENV_STATE_DIR" \
    XDG_CACHE_HOME="$XDG_CACHE_HOME" XDG_CONFIG_HOME="$XDG_CONFIG_HOME" \
    CUE_CACHE_DIR="$cache" "$bin" "$@"
}

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then
  offline_cuenv "$@"
fi
