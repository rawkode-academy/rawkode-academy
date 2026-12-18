#!/usr/bin/env bash
# Only list operations are legal in the fixture.
set -euo pipefail
if [[ $1 == version ]]; then echo 2.69.0; exit; fi
case "$1 $2 $3" in
  'baremetal server list')
    if [[ ${MOCK_ORDERED:-} == yes ]]; then
      echo '[{"name":"production-control-plane-01","project_id":"6f6da5bd-f7a3-45ac-b0f1-3aae5bd0f436","offer_id":"33333333-3333-3333-3333-333333333333","id":"55555555-5555-5555-5555-555555555555","protected":true,"boot_type":"normal","ips":[{"address":"192.0.2.1"}]}]' |
        jq 'if env.MOCK_RESCUE=="yes" then .[0].boot_type="rescue" else . end'
    else
      echo '[]'
    fi ;;
  'vpc private-network list')
    jq -n --arg mode "${MOCK_NETWORK:-}" '[{name:"production-private",dhcp_enabled:true,id:"11111111-1111-1111-1111-111111111111"}] | if $mode=="ambiguous" then .+. else . end' ;;
  'ipam ip list')
    echo '[{"address":"10.77.0.11/24","id":"22222222-2222-2222-2222-222222222222"}]' ;;
  'baremetal offer list')
    jq -n --arg stock "${MOCK_STOCK:-available}" '[{
      name:"EM-A610R-NVMe",subscription_period:"monthly",stock:$stock,enable:true,
      id:"33333333-3333-3333-3333-333333333333",price_per_month:{units:100},fee:{units:10},
      options:[{id:"44444444-4444-4444-4444-444444444444",private_network:{},subscription_period:"monthly",
        enabled:false,manageable:true,price:{units:1}}]}]' ;;
  'baremetal private-network list')
    jq -n --argjson vlan "${MOCK_VLAN:-123}" '[{server_id:"55555555-5555-5555-5555-555555555555",
      private_network_id:"11111111-1111-1111-1111-111111111111",ipam_ip_ids:["22222222-2222-2222-2222-222222222222"],
      status:"attached",vlan:$vlan}]' ;;
  *) echo 'Unexpected CLI call' >&2; exit 88 ;;
esac
