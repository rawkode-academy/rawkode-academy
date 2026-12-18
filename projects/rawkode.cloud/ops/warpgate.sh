#!/usr/bin/env bash
# cuenv may append task summaries to stdout. Write the two distinct Warpgate
# inputs directly, outside the cluster's GitOps bundle.
set -euo pipefail
umask 077
mkdir -p .tmp
dir=$(mktemp -d .tmp/warpgate.XXXXXXXX)
cue export ./render -e resources --out text >"$dir/resources.yaml"
cue export ./render -e warpgate --out yaml >"$dir/daemon-fragment.yaml"
printf 'Warpgate review files in %s\n' "$dir"
