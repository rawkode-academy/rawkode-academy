#!/usr/bin/env bash
# Build a public review proposal only. The provider never promotes it into
# an approval, and never obtains trusted fingerprints from the network.
source ops/common.sh cp01
stage=$1
[[ $stage == disks || $stage == peers ]]
[[ -n $deployment && $(cat "$ledger/authority") == "$project" ]]
[[ ! -e $ledger/$stage.json && ! -e $ledger/$stage.review.json ]]
for slot in cp01 cp02 cp03; do
  key="REVIEWED_${slot^^}_ID"
  id=${!key}
  [[ $(jq -er .server "$ledger/order-$slot.verified") == "$id" ]]
  if [[ $stage == peers ]]; then
    jq -cn --arg k "$slot" --arg id "$id" '{($k):{server_id:$id,fingerprint:""}}'
    continue
  fi
  (
    source ops/common.sh "$slot"
    known="$HOME/.ssh/rawkode-rescue-known-hosts"
    for ((i=0;i<120;i++)); do
      if [[ -s $known ]]; then
        inventory
        [[ $id == "${!key}" ]]
        public=$(jq -er '[.ips[].address|select(test("^[0-9.]+$"))]|select(length==1)|.[0]' <<<"$server")
        if [[ $(jq -r .boot_type <<<"$server") == rescue ]] &&
          serial=$(timeout 12 ssh -o BatchMode=yes -o StrictHostKeyChecking=yes -o ConnectTimeout=5 \
            -o UserKnownHostsFile="$known" "root@$public" 'lsblk -dnro SERIAL /dev/nvme0n1' | xargs); then
          [[ $serial =~ ^[a-zA-Z0-9._-]+$ ]]
          break
        fi
      fi
      sleep 3
    done
    : "${serial:?Missing independently verified rescue access}"
    image_path
    bash ops/image.sh "$slot" >/dev/null
    jq -cn --arg k "$slot" --arg id "$id" --arg serial "$serial" --arg vlan "$vlan" \
      --arg schematic "$(cat "$artifact.id")" --arg image "$(cut -d' ' -f1 "$artifact.sha256")" '
      {($k):{server_id:$id,disk_serial:$serial,vlan:$vlan,schematic:$schematic,image_sha256:$image,
      write_approval:("install-"+$id+"-"+$serial)}}'
  )
done >"$tmp/proposal"
jq -se 'select(length==3)|add' "$tmp/proposal" >"$tmp/rows"
# Refuse to overwrite even if another operator raced this process.
(set -C; cat "$tmp/rows" >"$ledger/$stage.review.json")
echo proposed
