# Exercise the real provider and exclusive ledger. Only HTTP and scw are fake.
sed -i '/^  resources:_graph.resources/d' env.cue
cat >>env.cue <<'CUE'
env:SCW_SECRET_KEY:{value:"fixture", policies:[{allowInfrastructure:["apply","plan","import"]}]}
infrastructure:resources:cp01:{
  type:"cloud_order"
  configuration:{
    slot:"cp01"
    private_ip:"10.77.0.11"
    project_id:"6f6da5bd-f7a3-45ac-b0f1-3aae5bd0f436"
    name:"production-control-plane-01"
    zone:"fr-par-1"
    offer_id:"33333333-3333-3333-3333-333333333333"
    option_id:"44444444-4444-4444-4444-444444444444"
    option_mode:"paid"
    monthly_cents:"10100"
    setup_cents:"1000"
    commitment:"one_month"
    network_id:"fr-par/11111111-1111-1111-1111-111111111111"
    ipam_id:"fr-par/22222222-2222-2222-2222-222222222222"
  }
}
CUE
cp "$src"/ops/{order.sh,journal.py,price.py} ops/
mkdir -p bin model "$HOME/.local/state/rawkode-cloud"
printf 'package cloud\ndeployment:production:{}\n' >model/deployment.cue
echo 6f6da5bd-f7a3-45ac-b0f1-3aae5bd0f436 >"$HOME/.local/state/rawkode-cloud/authority"
cat >bin/curl <<'MOCK'
#!/usr/bin/env bash
set -euo pipefail
grep -qx 'X-Auth-Token: fixture'
while [[ $1 != --json ]]; do shift; done
[[ $3 == https://api.scaleway.com/baremetal/v1/zones/fr-par-1/servers ]]
jq -e '(.commitment_period=="one_month" and .protected==true and .install==null and (.tags[2]|startswith("intent-")))' <<<"$2" >/dev/null
jq '.+{id:"55555555-5555-5555-5555-555555555555",status:"ready",commitment:{period:"one_month"},boot_type:"normal",options:[{id:.option_ids[0],status:"option_status_enable"}]}' <<<"$2" >allocated
echo POST >>orders
[[ -e acknowledge ]] || exit 28
cp allocated visible
cat allocated
MOCK
cat >bin/scw <<'MOCK'
#!/usr/bin/env bash
set -eu
case "$*" in
  version) echo 2.69.0 ;;
  "baremetal offer list "*)
    cat catalog ;;
  "baremetal server reboot 55555555-5555-5555-5555-555555555555 zone=fr-par-1 boot-type=rescue")
    [[ -f attached && -f $HOME/.local/state/rawkode-cloud/order-cp01.verified ]]
    echo rescue >>reboots ;;
  "ipam ip list "*) echo '[{"id":"22222222-2222-2222-2222-222222222222","address":"10.77.0.11/24"}]' ;;
  "baremetal server list "*) if [[ -f visible ]]; then jq -s . visible; else echo '[]'; fi ;;
  "baremetal private-network add "*)
    [[ $* == *"server-id=55555555-5555-5555-5555-555555555555 private-network-id=11111111-1111-1111-1111-111111111111 ipam-ip-ids.0=22222222-2222-2222-2222-222222222222" ]]
    touch attached ;;
  "baremetal private-network list "*)
    [[ -e attached ]] || exit 1
    echo '[{"server_id":"55555555-5555-5555-5555-555555555555","vlan":123,"status":"attached","private_network_id":"11111111-1111-1111-1111-111111111111","ipam_ip_ids":["22222222-2222-2222-2222-222222222222"]}]' ;;
  *) exit 1 ;;
esac
MOCK
chmod +x bin/{curl,scw}
export PATH="$work/bin:$PATH"
jq -n '
  def eur($n): {currency_code:"EUR",units:$n,nanos:0};
  [{id:"33333333-3333-3333-3333-333333333333",name:"EM-A610R-NVMe",subscription_period:"monthly",
    enable:true,stock:"available",price_per_month:eur(100),fee:eur(10),commitments_available:[{period:"one_month"}],
    options:[{id:"44444444-4444-4444-4444-444444444444",enabled:false,manageable:true,price:eur(1),
      subscription_period:"monthly",private_network:{}}]}]' >approved
cp approved catalog
order_test() {
  jq -e '.data.summary.create==1' result >/dev/null
  if [[ $mode == order-ok ]]; then
    for edit in '.price_per_month.nanos=1' '.fee.nanos=1' '.fee=null' '.options[0].price=null' \
      '.options[0].price.currency_code="USD"' '.options[0].subscription_period="hourly"' \
      '.options[0].id=.id' '.options[0].enabled=true' '.commitments_available=[{period:"one_year"}]'; do
      jq ".[0] |= ($edit)" approved >catalog
      if apply >refusal 2>&1; then exit 1; fi
      grep -q 'order refused' refusal
      [[ ! -f orders && ! -f $HOME/.local/state/rawkode-cloud/order-cp01.intent ]]
    done
    echo 'Refused unknown and over-cap prices, fees, options and commitments before any order.'
    cp approved catalog
    touch acknowledge
    apply
    plan
    jq -e '.data.summary.unchanged==1' result >/dev/null
    apply
    [[ -f attached && $(wc -l <orders) == 1 && $(wc -l <reboots) == 1 ]]
    echo "Verified one acknowledged mock order, attachment, rescue reboot and no-op"
    return
  fi
  if apply >refusal 2>&1; then exit 1; fi
  grep -q 'order refused' refusal
  [[ -s allocated ]]
  plan
  # Simulated eventual consistency. Nothing is visible, approval still matches.
  if apply >refusal 2>&1; then exit 1; fi
  grep -q "order refused" refusal
  [[ $(wc -l <orders) == 1 ]]
  target=$(cue export . -e infrastructure.resources.cp01.configuration |
    jq -c --arg id "$(jq -er .id allocated)" '.+{server_id:$id}')
  cp allocated visible
  if infra import cloud_order.cp01 "$target" >refusal 2>&1; then exit 1; fi
  touch attached
  jq '.tags[2]="wrong"' allocated >visible
  if infra import cloud_order.cp01 "$target" >refusal 2>&1; then exit 1; fi
  cp allocated visible
  if infra import cloud_order.cp01 "$(jq -c '.server_id=.offer_id' <<<"$target")" >refusal 2>&1; then exit 1; fi
  infra import cloud_order.cp01 "$target"
  plan
  jq -e '.data.summary.unchanged==1' result >/dev/null
  apply
  [[ $(wc -l <orders) == 1 ]]
  echo "One mock POST across lost reply and stale inventory. Verified ID, intent tag and attachment on import."
}
