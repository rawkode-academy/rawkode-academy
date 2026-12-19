# Exercise the actual production CUE with disposable state. Registry resources
# are replaced by their scalar public outputs. The local provider stays real.
mkdir -p projects/rawkode.cloud
cp -r "$src"/{lifecycle,model,render} projects/rawkode.cloud/
rm -f projects/rawkode.cloud/{model/site,render/approved}.cue
cat >projects/rawkode.cloud/model/site.cue <<'CUE'
package cloud
deployment:production:{
  buy:"three-EM-A610R-NVMe-fr-par-1-monthly"
  organizationID:"66666666-6666-6666-6666-666666666666"
  offerID:"33333333-3333-3333-3333-333333333333"
  optionID:"included"
  clusterCA:"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
  platformDigest:"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
  credentialGeneration:1
  isolation:"external-acl-confirmed"
  bootstrap:"initialize-empty-quorum"
  sources:{gateway:"10.77.0.21",recovery:"10.77.0.22"}
  gatewaySSHKey:"SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
}
CUE
sed -i '/rawkode-academy.*lifecycle/d; /^_graph:/,$d' env.cue
echo "infrastructure:state:turso:url: \"http://127.0.0.1:$port\"" >>env.cue
sed -e 's|../../projects/rawkode.cloud/.tmp/|.tmp/|' \
    -e 's/root.private.outputs.id/"fr-par\/11111111-1111-1111-1111-111111111111"/' \
    -e 's/root\["address_\\(k)"\].outputs.id/"fr-par\/22222222-2222-2222-2222-222222222222"/' \
    -e 's/"preflight", "address_\\(k)", "private"/"preflight"/' \
    -e 's/"cilium", "eso_login"/"cilium"/' \
    "$src/../../infrastructure/rawkode-cloud/production.cue" >production.cue
cue export . -e infrastructure.resources | jq -e 'length==17 and
  .machine_cp01.configuration.fingerprint.cuenvOutput.name=="peers" and
  .disks.configuration.cp01_id.cuenvOutput.name=="cp01" and
  .install_cp01.configuration.schematic.cuenvOutput.name=="disks" and
  .warpgate.dependsOn==["platform"]' >/dev/null
ledger="$HOME/.local/state/rawkode-cloud"
mkdir -p "$ledger"
cp "$src"/ops/{common,image,evidence}.sh ops/
cp -r projects/rawkode.cloud/{model,render} .
mkdir bin
cat >bin/scw <<'MOCK'
#!/usr/bin/env bash
set -eu
[[ $SCW_DEFAULT_ORGANIZATION_ID == 66666666-6666-6666-6666-666666666666 ]]
[[ $SCW_DEFAULT_PROJECT_ID == 6f6da5bd-f7a3-45ac-b0f1-3aae5bd0f436 ]]
case "$*" in
  "baremetal server list "*)
    n=${6#name=production-control-plane-0}
    jq -cn --arg n "$n" '[{name:("production-control-plane-0"+$n),id:("00000000-0000-0000-0000-00000000000"+$n),
      offer_id:"33333333-3333-3333-3333-333333333333",project_id:"6f6da5bd-f7a3-45ac-b0f1-3aae5bd0f436",
      tags:["rawkode-cloud",("cp0"+$n),"intent-test"],protected:true,boot_type:"rescue",ips:[{address:("192.0.2."+$n)}]}]' ;;
  "baremetal private-network list "*)
    jq -cn --arg id "${5#server-id=}" '[{server_id:$id,private_network_id:"network",ipam_ip_ids:[("ip-"+$id[-1:])],status:"attached",vlan:123}]' ;;
  "ipam ip list "*)
    jq -cn '[("1","2","3") as $n|{id:("ip-"+$n),address:("10.77.0.1"+$n+"/24")}]' ;;
  *) exit 1 ;;
esac
MOCK
cat >bin/ssh <<'MOCK'
#!/usr/bin/env bash
[[ $* =~ root@192.0.2.([123]) ]] || exit 1
echo LAB-"${BASH_REMATCH[1]}"
MOCK
cat >bin/curl <<'MOCK'
#!/usr/bin/env bash
case "$*" in
  *factory.talos.dev/schematics*) jq -cn '{id:("d"*64)}' ;;
  *factory.talos.dev/image/*) echo image >"${!#}" ;;
  *) exit 1 ;;
esac
MOCK
printf '#!/bin/sh\ntest -s "$2"\n' >bin/zstd
chmod +x bin/*
export PATH="$PWD/bin:$PATH"
mkdir "$HOME/.ssh"
echo mock >"$HOME/.ssh/rawkode-rescue-known-hosts"
echo 6f6da5bd-f7a3-45ac-b0f1-3aae5bd0f436 >"$ledger/authority"
cat >ops/order.sh <<'MOCK'
set -eu
[[ $SCW_DEFAULT_ORGANIZATION_ID == 66666666-6666-6666-6666-666666666666 ]]
[[ $SCW_DEFAULT_PROJECT_ID == 6f6da5bd-f7a3-45ac-b0f1-3aae5bd0f436 ]]
id="00000000-0000-0000-0000-00000000000${REVIEWED_SLOT#cp0}"
case $2 in
  allocate)
    [[ -e observed/preflight-cluster && ! -e observed/$id ]]
    touch "observed/$id"
    jq -cn --arg id "$id" --arg k "$REVIEWED_SLOT" --arg offer "$REVIEWED_OFFER_ID" '
      {server:$id,intent:{tag:"intent-test",attributes:{SLOT:$k,OFFER_ID:$offer,NETWORK_ID:"network",IPAM_ID:("ip-"+$k[-1:])}}}' \
      >"$HOME/.local/state/rawkode-cloud/order-$REVIEWED_SLOT.verified"
    echo "$id" ;;
  inspect) [[ $id == "$REVIEWED_SERVER_ID" && -e observed/$id ]]; echo ready ;;
  *) exit 1 ;;
esac
MOCK
sed -i '/if \[\[ $1 == etcd \]\]/,/^fi$/d; /case $1 in/a\
      preflight) ;;\
      etcd) [[ -e observed/machine-cp03 ]] ;;\
      warpgate) [[ -e observed/platform-cluster ]] ;;
' ops/resource.sh
production_test() {
  jq -e '.data.summary.create==17' result >/dev/null
  # Simulate the operator accepting the disk proposal, then independently
  # matching the three console keys. Production never auto-approves these.
  (
    for stage in disks peers; do
      for ((i=0;i<400;i++)); do
        [[ -s $ledger/$stage.review.json ]] && break
        sleep .1
      done
      if [[ $stage == disks ]]; then
        jq -e '.cp01.disk_serial=="LAB-1" and .cp03.vlan=="123"' "$ledger/disks.review.json" >/dev/null
        mv "$ledger/disks.review.json" "$ledger/disks.json"
      else
        jq 'with_entries(.value.fingerprint=(.key[-1:]+("A"*42)+"="))' "$ledger/peers.review.json" >"$ledger/accepted"
        mv "$ledger/accepted" "$ledger/peers.json"
      fi
    done
  ) &
  approvals=$!
  if ! apply; then kill "$approvals" 2>/dev/null || true; return 1; fi
  wait "$approvals"
  plan
  jq -e '.data.summary.unchanged==17' result >/dev/null
  apply
  [[ $(wc -l <observed/events) == 12 && $(tail -1 observed/events) == warpgate-cluster ]]
  sed -i 's/LAB-1/LAB-9/g' "$ledger/disks.json"
  if infra plan >refusal 2>&1; then exit 1; fi
  grep -q 'immutable disks approval' refusal
  echo 'Production order-to-Warpgate graph converged with simulated transports and refused changed disk approval.'
}
