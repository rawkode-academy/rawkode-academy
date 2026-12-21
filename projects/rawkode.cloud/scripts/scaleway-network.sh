#!/usr/bin/env bash
# Attach a Scaleway Elastic Metal server to the cluster's private network.
# Safe to run again. The private network option is billed monthly per server.
#
#   scaleway-network.sh <server-id> <private-ip>
set -euo pipefail

ZONE="${SCW_ZONE:-fr-par-1}"
REGION="${ZONE%-*}"
VPC="production"
NETWORK="rawkode-cloud-scaleway"
SUBNET="10.78.0.0/24"

server_id="${1:?Usage: $0 <server-id> <private-ip>}"
address="${2:?Usage: $0 <server-id> <private-ip>}"
: "${SCW_SECRET_KEY:?Set SCW_SECRET_KEY}"

api() {
  local method="$1" path="$2"; shift 2
  curl -sS --fail-with-body --max-time 30 -X "$method" -H @<(printf 'X-Auth-Token: %s' "$SCW_SECRET_KEY") \
    -H 'Content-Type: application/json' "https://api.scaleway.com${path}" "$@"
}
metal="/baremetal/v1/zones/${ZONE}"

server="$(api GET "${metal}/servers/${server_id}")"
[[ "$(jq -r .status <<<"$server")" == ready ]] || { echo "Server is $(jq -r .status <<<"$server"), not ready." >&2; exit 1; }
project="$(jq -r .project_id <<<"$server")"

network="$(api GET "/vpc/v2/regions/${REGION}/private-networks?project_id=${project}&name=${NETWORK}" |
  jq -r --arg n "$NETWORK" 'first(.private_networks[] | select(.name == $n)).id // empty')"
if [[ -z "$network" ]]; then
  vpc="$(api GET "/vpc/v2/regions/${REGION}/vpcs?project_id=${project}&name=${VPC}" |
    jq -er --arg n "$VPC" 'first(.vpcs[] | select(.name == $n)).id')"
  network="$(jq -n --arg p "$project" --arg v "$vpc" --arg n "$NETWORK" --arg s "$SUBNET" \
    '{project_id: $p, vpc_id: $v, name: $n, subnets: [$s]}' |
    api POST "/vpc/v2/regions/${REGION}/private-networks" --data-binary @- | jq -er .id)"
  echo "Created private network ${NETWORK} (${SUBNET})"
fi

if ! jq -e '.options[] | select(.name == "Private Network")' <<<"$server" >/dev/null; then
  option="$(api GET "${metal}/offers/$(jq -r .offer_id <<<"$server")" |
    jq -er 'first(.options[] | select(.name == "Private Network" and .manageable)).id')"
  api POST "${metal}/servers/${server_id}/options/${option}" --data '{}' >/dev/null
  echo "Enabled the private network option"
fi

attachments="/baremetal/v3/zones/${ZONE}/server-private-networks?server_id=${server_id}"
attachment() {
  api GET "$attachments" | jq -c --arg n "$network" 'first(.server_private_networks[] | select(.private_network_id == $n)) // empty'
}
if [[ -z "$(attachment)" ]]; then
  ip_id="$(api GET "/ipam/v1/regions/${REGION}/ips?private_network_id=${network}&page_size=100" |
    jq -r --arg a "$address" 'first(.ips[] | select((.address | split("/")[0]) == $a)).id // empty')"
  if [[ -z "$ip_id" ]]; then
    ip_id="$(jq -n --arg p "$project" --arg n "$network" --arg a "$address" \
      '{project_id: $p, source: {private_network_id: $n}, address: $a}' |
      api POST "/ipam/v1/regions/${REGION}/ips" --data-binary @- | jq -er .id)"
  fi
  # The option can take a moment to become active.
  for try in 1 2 3 4 5 6; do
    if out="$(jq -n --arg n "$network" --arg i "$ip_id" '{private_network_id: $n, ipam_ip_ids: [$i]}' |
      api POST "/baremetal/v3/zones/${ZONE}/servers/${server_id}/private-networks" --data-binary @-)"; then break; fi
    [[ "$try" == 6 ]] && { echo "$out" >&2; exit 1; }
    sleep 8
  done
fi

attachment | jq -r --arg a "$address" '"\($a): VLAN \(.vlan), \(.status)"'
