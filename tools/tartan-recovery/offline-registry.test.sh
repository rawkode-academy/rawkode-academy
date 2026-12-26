#!/usr/bin/env bash
# Operator smoke test for the disconnected Linux launcher. No operator record
# or production module is needed. "cue mod publish --out" is a local dry run.
set -euo pipefail
umask 077
dir=$(cd -- "$(dirname -- "$0")" && pwd -P)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
work=$(realpath -e -- "$work")
kit=$work/kit
mkdir -p "$work/src/cue.mod" "$work/home"
cat > "$work/src/cue.mod/module.cue" <<'CUE'
module: "tartan.rawkode.academy/drill"
language: version: "v0.18.0"
source: kind: "self"
CUE
cat > "$work/src/extension.cue" <<'CUE'
package drill
#Extension: {id: "drill.tartan.rawkode.academy", version: "0.1.0"}
CUE
env -i HOME="$work/home" CUE_REGISTRY=127.0.0.1:1+insecure \
  "$(command -v cue)" -C "$work/src" mod publish --out "$kit" v0.1.0 >/dev/null
revision=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
manifest=$(jq -er '.manifests | select(length == 1) | .[0].digest' "$kit/index.json")
digest() {
  local hash
  hash=$(sha256sum -- "$1")
  printf 'sha256:%s' "${hash%% *}"
}
record() {
  local pin=tartan.rawkode.academy/drill@"$1"
  jq -n --arg pin "$pin" '[$pin]' > "$kit/catalog.json"
  jq -n --arg module "$pin" --arg rev "$revision" --arg catalog "$(digest "$kit/catalog.json")" --arg manifest "$manifest" \
    '{format:1, revision:$rev, catalog:$catalog, manifests:[{module:$module,digest:$manifest}],
      live:{complete:true,pins:[$module]}, rollback:{complete:true,pins:[]}, backups:{complete:true,pins:[]}}' > "$kit/record.json"
}
verify() {
  local expected=$1 status=0
  "$dir/offline-registry.sh" "$revision" "$(digest "$kit/record.json")" "$kit" > "$work/result" 2>"$work/diagnostics" || status=$?
  [[ $status == "$expected" ]]
  ! grep -q 'tartan.rawkode.academy/drill' "$work/result" "$work/diagnostics"
}
record v0.1.0
verify 0
jq -e '.ok and .verified == 1 and .lookups == 5 and .imports == 1' "$work/result" >/dev/null
# An independent reviewer must account for all three scopes.
jq 'del(.rollback) | .backups.pins = ["tartan.rawkode.academy/drill@v0.0.1"]' "$kit/record.json" > "$work/omissions"
mv -- "$work/omissions" "$kit/record.json"
verify 1
jq -e '(.ok | not) and .incomplete == ["rollback"] and .missing == 1 and .imports == 1' "$work/result" >/dev/null
# Even a trusted, internally consistent digest cannot turn 0.1.0 into 0.2.0.
record v0.2.0
verify 2
record v0.1.0
printf '%s' broken > "$kit/blobs/sha256/${manifest#sha256:}"
verify 1
jq -e '(.ok | not) and .corrupt == 1 and .imports == 0 and .lookups == 0' "$work/result" >/dev/null
echo 'The disconnected registry accepted the fixture and refused incomplete, mislabeled and corrupt records.'
