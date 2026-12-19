#!/usr/bin/env bash
# This Scaleway project and zone are dedicated to the three approved nodes.
# Refuse every server not represented by a verified allocation, even if
# renamed. guard.py separately checks these IDs against the Cuenv tenant.
set -euo pipefail
ledger="$HOME/.local/state/rawkode-cloud"
fleet=$(cue export ./model -e production)
project=$(jq -r .project <<<"$fleet")
zone=$(jq -r .zone <<<"$fleet")
[[ -d $ledger && ! -L $ledger && -O $ledger && $(stat -c %a "$ledger") == 700 ]]
[[ $(cat "$ledger/authority") == "$project" ]]
receipts=()
for slot in cp01 cp02 cp03; do
  f="$ledger/order-$slot.verified"
  if [[ -e $f ]]; then
    [[ -f $f && -O $f && ! -L $f && $(stat -c %a "$f") == 600 ]]
    receipts+=("$f")
  else
    [[ ! -e $ledger/order-$slot.intent ]]
  fi
done
approved=$(jq -cs '.' "${receipts[@]}" </dev/null)
timeout 45 scw baremetal server list zone="$zone" project-id="$project" -o json |
  jq -e --argjson approved "$approved" --argjson fleet "$fleet" '
    type=="array" and length==($approved|length) and
    ([.[].id]|unique|length)==length and
    all(.[]; . as $s | any($approved[];
      .intent.attributes as $a | .server==$s.id and
      $s.project_id==$fleet.project and $s.protected==true and $s.offer_id==$a.OFFER_ID and
      $s.name==$fleet.nodes[$a.SLOT].name and
      ($s.tags|sort)==(["rawkode-cloud",$a.SLOT,.intent.tag]|sort)))' >/dev/null
