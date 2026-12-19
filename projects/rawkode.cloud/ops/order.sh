#!/usr/bin/env bash
# Single-shot create. An unknown outcome requires reconciliation by stable ID.
set -euo pipefail
umask 077
exec 3>&1 >/dev/null
[[ $1 == order ]]
scw version | grep -Eq '(^|[[:space:]])v?2[.]69[.]0([[:space:]]|$)'
zone=$REVIEWED_ZONE
name=$REVIEWED_NAME
slot=$REVIEWED_SLOT
project=$REVIEWED_PROJECT_ID
REVIEWED_NETWORK_ID=${REVIEWED_NETWORK_ID#fr-par/}
REVIEWED_IPAM_ID=${REVIEWED_IPAM_ID#fr-par/}
network=$REVIEWED_NETWORK_ID
reservation=$REVIEWED_IPAM_ID
[[ $name == "production-control-plane-${slot#cp}" && $REVIEWED_PRIVATE_IP == "10.77.0.1${slot#cp0}" ]]
journal() { python3 -I ops/journal.py order "$1"; }
inventory() {
  timeout 30 scw baremetal server list zone="$zone" project-id="$project" name="$name" -o json |
    jq -ce --arg n "$name" 'map(select(.name==$n))'
}
identity() {
  inventory | jq -e --arg id "$REVIEWED_SERVER_ID" --arg p "$project" --arg offer "$REVIEWED_OFFER_ID" \
    --arg option "$REVIEWED_OPTION_ID" --arg tag "$tag" --arg slot "$slot" '
      length==1 and (.[0] | .id==$id and .project_id==$p and .offer_id==$offer and .protected==true and
      (.tags|sort)==(["rawkode-cloud",$slot,$tag]|sort) and .status=="ready" and
      ($option=="included" or any(.options[]; .id==$option and .status=="option_status_enable")))'
}
attached() {
  timeout 30 scw baremetal private-network list zone="$zone" server-id="$REVIEWED_SERVER_ID" -o json |
    jq -e --arg id "$REVIEWED_SERVER_ID" --arg net "$network" --arg addr "$reservation" '
      length==1 and (.[0] | .server_id==$id and .private_network_id==$net and .status=="attached"
      and .ipam_ip_ids==[$addr] and (.vlan | type=="number" and floor==. and .>=1 and .<=4094))'
}
wait_for() {
  for ((attempt=0;attempt<60;attempt++)); do
    if "$1"; then return; fi
    sleep 5
  done
  return 1
}
timeout 30 scw ipam ip list region=fr-par project-id="$project" private-network-id="$network" -o json |
  jq -e --arg id "$reservation" --arg ip "$REVIEWED_PRIVATE_IP" '
    map(select(.id==$id and (.address|split("/")[0])==$ip)) | length==1'
case $2 in
  allocate)
    inventory | jq -e 'length==0'
    # Revalidate the actual offer and network option before the paid POST.
    if [[ -f model/deployment.cue ]]; then
      timeout 30 scw baremetal offer list zone="$zone" subscription-period=monthly name=EM-A610R-NVMe -o json |
        jq -e --arg offer "$REVIEWED_OFFER_ID" --arg option "$REVIEWED_OPTION_ID" '
          map(select(.id==$offer and .name=="EM-A610R-NVMe" and .subscription_period=="monthly" and
          .enable and (.stock|IN("available","low")) and .price_per_month!=null)) |
          length==1 and any(.[0].options[]; .private_network!=null and
            (if $option=="included" then .enabled else .id==$option and .manageable and .price!=null end))'
    fi
    : "${SCW_SECRET_KEY:?}"
    tag=$(journal claim)
    payload=$(jq -cn --arg project "$project" --arg name "$name" --arg offer "$REVIEWED_OFFER_ID" \
      --arg option "$REVIEWED_OPTION_ID" --arg slot "$slot" --arg tag "$tag" '
      {project_id:$project,name:$name,offer_id:$offer,protected:true,tags:["rawkode-cloud",$slot,$tag],
      option_ids:([$option]|map(select(.!="included")))}')
    # No SDK retry, redirects, token in argv, user curl config or response logging.
    REVIEWED_SERVER_ID=$(printf 'X-Auth-Token: %s\n' "$SCW_SECRET_KEY" |
      curl -q --http1.1 --retry 0 --connect-timeout 10 --max-time 90 -fsS -H @- --json "$payload" \
        "https://api.scaleway.com/baremetal/v1/zones/$zone/servers" |
      jq -er '.id|select(test("^[a-f0-9]{8}(-[a-f0-9]{4}){3}-[a-f0-9]{12}$"))')
    export REVIEWED_SERVER_ID
    wait_for identity
    timeout 90 scw baremetal private-network add zone="$zone" server-id="$REVIEWED_SERVER_ID" \
      private-network-id="$network" ipam-ip-ids.0="$reservation"
    wait_for attached
    identity
    journal complete
    # Only this just-created protected UUID may be put into rescue. An
    # ambiguous reboot is recovered by inspection/import, never a new POST.
    if [[ -f model/deployment.cue ]] && cue export ./model -e deployment | jq -e '.production != null'; then
      live=$(inventory | jq -ce 'select(length==1) | .[0]')
      jq -e --arg id "$REVIEWED_SERVER_ID" '.id==$id and .protected and .install==null' <<<"$live"
      if [[ $(jq -er .boot_type <<<"$live") != rescue ]]; then
        timeout 90 scw baremetal server reboot "$REVIEWED_SERVER_ID" zone="$zone" boot-type=rescue
      fi
    fi
    echo "$REVIEWED_SERVER_ID" >&3 ;;
  adopt|inspect)
    tag=$(journal tag)
    identity
    attached
    if [[ $2 == adopt ]]; then journal complete; fi
    journal verify
    echo ready >&3 ;;
  *) exit 1 ;;
esac
