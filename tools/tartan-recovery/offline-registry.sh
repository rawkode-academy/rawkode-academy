#!/usr/bin/env bash
# Run from a reviewed, independent copy on a Linux recovery host.
# Only local inputs are mounted. The two registries exist in this network
# namespace only, with no parent environment, remote route or persistent cache.
set -euo pipefail
umask 077
if [[ $# != 3 || ! $1 =~ ^[0-9a-f]{40}$ || ! $2 =~ ^sha256:[0-9a-f]{64}$ ]]; then
  echo 'Usage: offline-registry.sh REVISION RECORD_SHA256 KIT_DIRECTORY' >&2
  exit 2
fi
source_dir=$(cd -- "$(dirname -- "$0")" && pwd -P)
kit=$(realpath -e -- "$3")
for f in "$kit"/{catalog.json,record.json} "$source_dir"/{modules,registry}.ts; do
  [[ -f $f && ! -L $f ]] || exit 2
done
for d in "$kit"/blobs{,/sha256}; do
  [[ -d $d && ! -L $d ]] || exit 2
done
bad=$(find "$kit/blobs/sha256" -mindepth 1 -maxdepth 1 ! -type f -print -quit)
[[ -z $bad ]] || exit 2
cue=$(realpath -e -- "$(command -v cue)")
bun=$(realpath -e -- "$(command -v bun)")
# Use a trusted host with the reviewed Linux tools on PATH. Preserve a
# nonzero exit when the namespace or the registry could not be created.
exec bwrap --die-with-parent --new-session --clearenv --unshare-all --cap-drop ALL \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin \
  --proc /proc --dev /dev --tmpfs /tmp --dir /tmp/home \
  --setenv HOME /tmp/home --setenv TMPDIR /tmp --setenv PATH /usr/bin:/bin \
  --setenv CUE_REGISTRY none --ro-bind "$cue" /drill/cue --ro-bind "$bun" /drill/bun \
  --ro-bind "$source_dir/modules.ts" /drill/modules.ts \
  --ro-bind "$source_dir/registry.ts" /drill/registry.ts \
  --ro-bind "$kit/record.json" /kit/record.json --ro-bind "$kit/catalog.json" /kit/catalog.json \
  --ro-bind "$kit/blobs/sha256" /kit/blobs/sha256 --chdir /drill \
  -- /usr/bin/timeout 300 /drill/bun --no-env-file registry.ts "$1" "$2"
