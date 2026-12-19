# Exercise the actual production CUE with disposable state. The eight registry
# resources use disposable provider operations with the same dependency edges.
# Substitute the scalar public IDs those two registry provider types produce.
mkdir -p projects/rawkode.cloud
cp -r "$src"/{lifecycle,model,render} projects/rawkode.cloud/
rm -f projects/rawkode.cloud/{model/site,render/approved}.cue
cat >projects/rawkode.cloud/model/site.cue <<'CUE'
package cloud
deployment:production:{
  buy:"three-EM-A610R-NVMe-fr-par-1-monthly"
  organizationID:"66666666-6666-6666-6666-666666666666"
  offerID:"33333333-3333-3333-3333-333333333333"
  optionID:"44444444-4444-4444-4444-444444444444"
  optionMode:"paid"
  commitment:"one_month"
  maxMonthlyCents:10100
  maxSetupCents:1000
  clusterCA:"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
  credentialGeneration:1
  isolation:"external-acl-confirmed"
  bootstrap:"initialize-empty-quorum"
  sources:{gateway:"10.77.0.21",recovery:"10.77.0.22"}
  gatewaySSHKey:"SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
}
CUE
sed -i '/rawkode-academy.*lifecycle/d; /^_graph:/,$d' env.cue
echo "infrastructure:state:turso:url: \"http://127.0.0.1:$port\"" >>env.cue
sed -i 's/disposable-cloud-test/infrastructure-rawkode-cloud/' env.cue
legacy="$work/projects/rawkode.cloud"
mkdir -p infrastructure/rawkode-cloud
mv env.cue ops .tmp observed infrastructure/rawkode-cloud/
cd infrastructure/rawkode-cloud
cp "$src/../../infrastructure/rawkode-cloud/gate.cue" gate.cue
mkdir "$legacy/ops"
cp "$src"/ops/guard.py "$legacy/ops/"
cat >"$legacy/ops/check-owner.sh" <<'MOCK'
[[ ! -f observed-flux ]]
MOCK
mkdir "$legacy/.tmp"
cp .tmp/terraform-provider-cloud "$legacy/.tmp/"
cat >"$legacy/env.cue" <<CUE
package cuenv
import "github.com/cuenv/cuenv/schema"
schema.#Base...
schema.#Project
name:"rawkode-cloud"
infrastructure:{
  state:turso:url:"http://127.0.0.1:$port"
  providers:{}
  resources:{}
}
CUE
sed -e 's|../../projects/rawkode.cloud/.tmp/|.tmp/|' \
    -e 's/root.private.outputs.id/"fr-par\/11111111-1111-1111-1111-111111111111"/' \
    -e 's/root\["address_\\(k)"\].outputs.id/"fr-par\/22222222-2222-2222-2222-222222222222"/' \
    "$src/../../infrastructure/rawkode-cloud/production.cue" >production.cue
cat >>env.cue <<'CUE'
infrastructure:providers:cloud:{source:"rawkode/cloud",path:".tmp/terraform-provider-cloud"}
infrastructure:resources: {
  for i, name in ["vpc","private","address_cp01","address_cp02","address_cp03","observer","eso","eso_login"] {
    (name): {
      type:"cloud_gateway"
      configuration:{
        cluster_ca:"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        revision:"fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff\(i)"
      }
    }
  }
}
CUE
# A real isolated Git commit, independent of all repository and user settings.
(
  cd "$work"
  export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
  git init -q
  git add projects/rawkode.cloud/{model,render,lifecycle,ops}
  git add infrastructure/rawkode-cloud/*.cue
  git rm --cached -q projects/rawkode.cloud/model/site.cue
  git -c user.name=Fixture -c user.email=fixture@example.invalid commit -qm fixture
)
cue export . -e infrastructure.resources | jq -e 'length==25 and
  .machine_cp01.configuration.fingerprint.cuenvOutput.name=="peers" and
  .disks.configuration.cp01_id.cuenvOutput.name=="cp01" and
  .install_cp01.configuration.schematic.cuenvOutput.name=="disks" and
  .warpgate.dependsOn==["platform"]' >/dev/null
ledger="$HOME/.local/state/rawkode-cloud"
mkdir -p "$ledger"
cp "$src"/ops/{common,image,evidence,fleet}.sh ops/
cp -r "$legacy"/{model,render} .
mkdir bin
cat >bin/scw <<'MOCK'
#!/usr/bin/env bash
set -eu
[[ $SCW_DEFAULT_ORGANIZATION_ID == 66666666-6666-6666-6666-666666666666 ]]
[[ $SCW_DEFAULT_PROJECT_ID == 6f6da5bd-f7a3-45ac-b0f1-3aae5bd0f436 ]]
case "$*" in
  "baremetal server list "*" -o json")
    if [[ $6 == -o ]]; then
      if [[ -e observed/unowned ]]; then echo '[{"id":"foreign"}]'; exit; fi
      for n in 1 2 3; do
        if [[ -e observed/00000000-0000-0000-0000-00000000000$n ]]; then
          "$0" "$1" "$2" "$3" "$4" "$5" "name=production-control-plane-0$n" -o json
        fi
      done | jq -sc 'add // []'
      exit
    fi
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
echo fixture >"$HOME/.ssh/rawkode-warpgate"
echo fixture >"$ledger/talos-secrets.yaml"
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
    jq .intent "$HOME/.local/state/rawkode-cloud/order-$REVIEWED_SLOT.verified" >"$HOME/.local/state/rawkode-cloud/order-$REVIEWED_SLOT.intent"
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
mv ops/resource.sh ops/fixture.sh
cat >ops/resource.sh <<'ADAPTER'
set -euo pipefail
if [[ $1 == preflight ]]; then bash ops/fleet.sh; fi
if [[ $1 == gateway && $REVIEWED_REVISION == fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff? ]]; then
  mark=observed/base-${REVIEWED_REVISION: -1}
  case $2 in
    apply)
      echo "$mark" >>observed/base-events
      [[ -e observed/preflight-cluster && ! -e $mark ]]
      touch "$mark"; echo applied ;;
    preflight|read) if [[ -e $mark ]]; then echo ready; else echo absent; fi ;;
    *) exit 1 ;;
  esac
else
  exec bash ops/fixture.sh "$@"
fi
ADAPTER
production_test() {
  jq -e '.data.summary.create==25' result >/dev/null
  # Even the full guard must reject these inputs before resolving remote
  # state or contacting a provider. Record any attempted external call.
  mkdir sentinels
  for tool in cuenv kubectl scw ssh curl; do
    printf '#!/bin/bash\ntouch "%s/observed/external"\nexit 1\n' "$work/infrastructure/rawkode-cloud" >"sentinels/$tool"
    chmod +x "sentinels/$tool"
  done
  input_check() {
    env -i PATH="$PWD/sentinels:$PATH" HOME="$HOME" CUE_CACHE_DIR="$cache" \
      INFISICAL_CLIENT_ID=fixture INFISICAL_CLIENT_SECRET="${secret-fixture}" \
      python3 -I "$legacy/ops/guard.py" "$@"
  }
  input_check --local
  if secret= input_check >refusal 2>&1; then exit 1; fi
  grep -q 'INFISICAL_CLIENT_SECRET' refusal
  for file in "$ledger/authority" "$ledger/talos-secrets.yaml" "$HOME/.ssh/rawkode-warpgate" "$legacy/.tmp/terraform-provider-cloud"; do
    mv "$file" "$file.off"
    if input_check >refusal 2>&1; then exit 1; fi
    mv "$file.off" "$file"
  done
  cp "$legacy/render/platform.cue" original
  echo '// changed' >>"$legacy/render/platform.cue"
  if input_check >refusal 2>&1; then exit 1; fi
  grep -q 'unchanged render files' refusal
  mv original "$legacy/render/platform.cue"
  [[ ! -e observed/external && ! -e observed/events && ! -e observed/base-events ]]
  echo 'Missing local inputs and modified source rejected before external commands.'
  mv "$legacy/model/site.cue" "$legacy/model/site.off"
  plan
  jq -e '.data.summary.create==8' result >/dev/null
  if apply >refusal 2>&1; then exit 1; fi
  grep -q RAWKODE_FLEET_GUARD refusal
  [[ ! -e observed/base-events ]]
  mv "$legacy/model/site.off" "$legacy/model/site.cue"
  plan
  for bad in observed/unowned "$ledger/order-cp01.intent"; do
    touch "$bad"
    if apply >refusal 2>&1; then echo "Unexpected acceptance of $bad"; exit 1; fi
    [[ ! -e observed/events && ! -e observed/preflight-cluster && ! -e observed/base-events ]]
    case $bad in
      observed/unowned) grep -q 'cloud_preflight' refusal ;;
      *) grep -q RAWKODE_FLEET_GUARD refusal ;;
    esac
    infra state list
    jq -e '.data.resources==[]' result >/dev/null
    unlink "$bad"
  done
  echo 'Rejected unmanaged fleet and orphan intent before writes.'
  INFISICAL_CLIENT_ID=fixture INFISICAL_CLIENT_SECRET=fixture python3 -I "$legacy/ops/guard.py"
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
  # Execute the operator's interactive command under a pseudo-terminal.
  # The only backend and provider are the isolated ones asserted by lab.sh.
  interactive_apply() {
    printf 'yes\n' | env -i PATH="$PATH" HOME="$HOME" CUE_CACHE_DIR="$cache" \
      INFISICAL_CLIENT_ID=fixture INFISICAL_CLIENT_SECRET=fixture \
      script -qec 'cuenv infra apply' /dev/null >interactive || return 1
    grep -q 'to apply these changes' interactive
  }
  if ! interactive_apply; then kill "$approvals" 2>/dev/null || true; return 1; fi
  wait "$approvals"
  plan
  jq -e '.data.summary.unchanged==25' result >/dev/null
  apply
  [[ $(wc -l <observed/events) == 12 && $(tail -1 observed/events) == warpgate-cluster ]]
  [[ $(wc -l <observed/base-events) == 8 ]]
  echo drift >observed/platform-cluster
  plan
  jq -e '.data.summary.update==1' result >/dev/null
  touch "$legacy/observed-flux"
  if apply >refusal 2>&1; then exit 1; fi
  grep -q RAWKODE_FLEET_GUARD refusal
  [[ $(wc -l <observed/events) == 12 && $(cat observed/platform-cluster) == drift ]]
  unlink "$legacy/observed-flux"
  interactive_apply
  plan
  jq -e '.data.summary.unchanged==25' result >/dev/null
  echo 'Interactive cuenv infra apply created 25 resources, refused Flux ownership, repaired platform drift and replanned unchanged.'
  # Recheck ownership on refresh, even with a previously approved plan.
  echo drift >observed/warpgate-cluster
  unlink observed/base-1
  plan
  jq -e '.data.summary.update==2' result >/dev/null
  touch observed/unowned
  if apply >refusal 2>&1; then exit 1; fi
  grep -q 'cloud_preflight' refusal
  [[ $(wc -l <observed/base-events) == 8 && $(wc -l <observed/events) == 13 ]]
  unlink observed/unowned
  # Populate the *other* tenant on the same disposable backend. The production
  # guard must now refuse even a plan that would only repair service drift.
  cat >>"$legacy/env.cue" <<'CUE'
infrastructure: {
  providers:cloud:{source:"rawkode/cloud",path:".tmp/terraform-provider-cloud"}
  resources:old:{
    type:"cloud_gateway"
    configuration:{
      cluster_ca:"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
      revision:"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    }
  }
}
CUE
  cat >"$legacy/ops/resource.sh" <<'LEGACY'
case $2 in preflight) echo absent ;; apply) echo applied ;; read) echo ready ;; esac
LEGACY
  (cd "$legacy"; plan; apply)
  plan
  jq -e '.data.summary.update==2' result >/dev/null
  if apply >refusal 2>&1; then exit 1; fi
  grep -q RAWKODE_FLEET_GUARD refusal
  [[ $(wc -l <observed/events) == 13 && $(cat observed/warpgate-cluster) == drift ]]
  [[ $(wc -l <observed/base-events) == 8 && ! -e observed/base-1 ]]
  echo 'Legacy state in the other Cuenv tenant blocked all repair writes.'
  sed -i 's/LAB-1/LAB-9/g' "$ledger/disks.json"
  if infra plan >refusal 2>&1; then exit 1; fi
  grep -q 'immutable disks approval' refusal
  echo 'Production order-to-Warpgate graph converged with simulated transports and refused changed disk approval.'
}
