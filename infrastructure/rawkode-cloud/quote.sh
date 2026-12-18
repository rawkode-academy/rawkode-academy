#!/usr/bin/env bash
# Resolve IDs from live provider data without ordering or modifying a server.
set -euo pipefail
slot=${1:?expected cp01, cp02 or cp03}
fleet=$(cue export ../../projects/rawkode.cloud/model -e production)
read -r region zone project network offer period ip name < <(
  jq -er --arg k "$slot" 'select(.nodes[$k]) |
    [.region,.zone,.project,.network,.offer,.billing,.nodes[$k].ip,.nodes[$k].name] | @tsv' <<<"$fleet"
)
[[ $(cue export . -e _orders | jq --arg k "$slot" 'has($k)') == false ]] || { echo "Already ordered or invalid inventory" >&2; exit 1; }
unique='def one: if length == 1 then .[0] else error("expected one result, got \(length)") end;'
scw baremetal server list zone="$zone" project-id="$project" name="$name" -o json |
  jq -e --arg name "$name" 'all(.[]; .name != $name)' >/dev/null || { echo "Check existing server before ordering" >&2; exit 1; }
net=$(scw vpc private-network list region="$region" project-id="$project" name="$network" -o json |
  jq -er --arg n "$network" "$unique"' map(select(.name==$n and .dhcp_enabled==true)) | one.id // error("no network ID")')
addr=$(scw ipam ip list region="$region" project-id="$project" private-network-id="$net" attached=false -o json |
  jq -er --arg ip "$ip" "$unique"' map(select((.address|split("/")[0])==$ip)) | one.id // error("no reserved IP")')
sku=$(scw baremetal offer list zone="$zone" subscription-period="$period" name="$offer" -o json |
  jq -ce --arg offer "$offer" --arg period "$period" "$unique"'
    map(select(.name==$offer and .subscription_period==$period and .enable==true and (.stock=="available" or .stock=="low") and .price_per_month != null)) | one |
    . as $sku | [.options[] | select(.private_network != null and (.subscription_period==$period or .subscription_period=="unknown_subscription_period"))] |
    if any(.[]; .enabled) then [] else [map(select(.manageable and .price != null)) | one] end |
    {offerID:$sku.id, options:map({id:.id}), costs:{server:$sku.price_per_month,setup:$sku.fee,options:map(.price)}}')
jq '.costs' <<<"$sku" >&2
row=$(jq -ce --arg net "$net" --arg addr "$addr" 'del(.costs) + {networkID:$net, ipamID:$addr}' <<<"$sku")
# Check IDs against the CUE schema before printing the reviewable change.
printf '%s\n' "$row" | cue vet ../../projects/rawkode.cloud/model -d '#Order' json: -
printf '_orders: %s: %s\n' "$slot" "$row"
