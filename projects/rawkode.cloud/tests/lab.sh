#!/usr/bin/env bash
# Run in projects/rawkode.cloud. Never load the checkout's state or credentials.
set -euo pipefail
umask 077
src=$PWD
mode=${1:-fixture}
case $mode in fixture|qemu|qemu-plan|api|order|order-ok|production|metal-plan) ;; *) exit 2;; esac
[[ $(cuenv --version) == "cuenv 0.92.1" ]] || { echo "Use cuenv 0.92.1" >&2; exit 1; }
[[ -x .tmp/terraform-provider-cloud ]] || { echo "Run cuenv task build-provider first" >&2; exit 1; }
work=$(mktemp -d)
api= etcd= sql= vm=
cleanup() {
  for pid in "${api:-}" "${etcd:-}"; do
    if [[ -n $pid ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" || true; fi
  done
  if [[ -n ${sql:-} ]]; then kill "$sql" 2>/dev/null || true; wait "$sql" || true; fi
  if [[ -n ${vm:-} ]]; then
    timeout 90 talosctl cluster destroy --state "$work/vms" --name "$vm" || { echo "Inspect $work/vms" >&2; return 1; }
  fi
  rm -rf -- "$work"
}
trap cleanup EXIT
trap "exit 130" INT TERM
port=$(python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1])')
mkdir -p "$work"/{cue.mod,ops,.tmp,home,observed}
cp ../../cue.mod/module.cue "$work/cue.mod/"
cp -r lifecycle "$work/"
cp .tmp/terraform-provider-cloud "$work/.tmp/"
cp tests/fixture.sh "$work/ops/resource.sh"
cache=${CUE_CACHE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/cue}
cd "$work"
export HOME="$work/home" CUE_CACHE_DIR="$cache"
unset KUBECONFIG TALOSCONFIG
sqld --http-listen-addr "127.0.0.1:$port" --db-path "$work/test.db" >sqld.log 2>&1 &
sql=$!
for ((i=0;i<60;i++)); do
  kill -0 "$sql" || { tail sqld.log; exit 1; }
  if curl --noproxy '*' -sSf "http://127.0.0.1:$port/health" >/dev/null 2>&1; then break; fi
  sleep .1
done
cat >env.cue <<'CUE'
package cuenv
import (
  "github.com/cuenv/cuenv/schema"
  "github.com/rawkode-academy/rawkode-academy/lifecycle"
)
schema.#Base...
schema.#Project
name:"disposable-cloud-test"
_graph:lifecycle.#Rollout & {
  machineIntent:"test"
  ciliumIntent:"test"
  platformIntent:"test"
  admission:{
    isolation:"external-acl-confirmed"
    bootstrap:"initialize-empty-quorum"
    platformDigest:"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
    credentialGeneration:1
  enrollment:verified:{cp01:"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",cp02:"BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBA=",cp03:"CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCA="}
    for k in ["1","2","3"] {
      "cp0\(k)":{
        serverID:"00000000-0000-0000-0000-00000000000\(k)"
        serial:"DISPOSABLE-\(k)"
        approveWrite:"install-00000000-0000-0000-0000-00000000000\(k)-DISPOSABLE-\(k)"
        vlan:123
        imageSHA256:"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
        schematic:"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"
      }
    }
  }
}
infrastructure:{
  providerEnvironment:"isolated"
  providers:_graph.providers
  resources:_graph.resources
}
CUE
echo "infrastructure:state:turso:url: \"http://127.0.0.1:$port\"" >>env.cue
if [[ $mode != qemu* ]]; then
  cat >>env.cue <<'CUE'
_graph: {
  admission:clusterCA:"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
  nodes:{for k in ["1","2","3"] {"cp0\(k)": {name:"lab-\(k)",ip:"10.5.0.1\(k)"}}}
}
CUE
else
  source "$src/tests/qemu.sh"
fi
if [[ $mode == fixture ]]; then
  mkdir bin
  cp "$src/tests/talos.sh" bin/talosctl
  chmod +x bin/talosctl
  cp "$src/ops/resource.sh" ops/etcd.sh
  talosctl gen config lab https://10.5.0.11:6443 --talos-version v1.13.14 -t talosconfig -o controller
  ca=$(cue export yaml: controller | jq -er '.contexts[.context].ca' |
    base64 -d | openssl x509 -outform DER | sha256sum | cut -d' ' -f1)
  sed -i "s/a\{64\}/$ca/" env.cue
  cue export . -e _graph.nodes | jq '{nodes:.}' >fleet
  cat >ops/common.sh <<'COMMON'
fleet=$(cat fleet)
version=v1.13.14
export TALOSCONFIG="$PWD/controller"
talos_access() { [[ -s controller ]]; }
COMMON
fi
if [[ $mode == api ]]; then source "$src/tests/api.sh"; fi
if [[ $mode == order* ]]; then source "$src/tests/order.sh"; fi
if [[ $mode == production ]]; then source "$src/tests/production.sh"; fi
if [[ $mode == metal-plan ]]; then
  # Reuse the real composition with only the backend and inventory replaced.
  mkdir -p projects/rawkode.cloud
  cp -r "$src"/{lifecycle,model,render} projects/rawkode.cloud/
  # No operator-supplied private source is used in a disposable plan.
  rm -f projects/rawkode.cloud/model/site.cue
  render=projects/rawkode.cloud/render
  if [[ -f "$render/approved.cue" ]]; then mv "$render/approved.cue" ./unused; fi
  printf 'package render\n#ApprovedSources: {gateway: "10.77.0.21", recovery: "10.77.0.22"}\n' >"$render/fixture.cue"
  sed -n '/^_commission:production:{/,/^}$/p' "$src/tests/graph.sh" >admission
  awk '/state: s3:/ {skip=1; depth=0} skip {depth+=gsub(/{/,"{")-gsub(/}/,"}"); if(depth==0)skip=0; next} {print}' "$src/infrastructure.cue" >infrastructure.cue
  cat admission >>infrastructure.cue
  sed -i '/rawkode-academy.*lifecycle/d; /^_graph:/,$d' env.cue
  echo "infrastructure:state:turso:url: \"http://127.0.0.1:$port\"" >>env.cue
fi
cue export . -e infrastructure | jq -e --arg url "http://127.0.0.1:$port" '
  .state=={turso:{url:$url}} and all(.providers[]; (.path|startswith(".tmp/")))' >/dev/null
infra() {
  local -a fixture_env=()
  if [[ $mode == production ]]; then
    fixture_env=(INFISICAL_CLIENT_ID=fixture INFISICAL_CLIENT_SECRET=fixture)
  fi
  if ! env -i "${fixture_env[@]}" PATH="$PATH" HOME="$HOME" CUE_CACHE_DIR="$CUE_CACHE_DIR" cuenv infra "$@" --json --show-diagnostics >result 2>err; then
    jq -r '.error // .message // .status' result >&2 || true
    if [[ -f adapter.err ]]; then tail -6 adapter.err; fi
    if [[ $mode == qemu && -f observations ]]; then
      tail -15 observations >&2
      # Only the isolated VM addresses. Exclude event text and serial logs.
      for guest in 10.5.0.{2,3,4}; do
        timeout 5 talosctl -e "$guest" -n "$guest" service 2>/dev/null |
          awk 'NR>1 && $2~/^(etcd|kubelet|apid|cri)$/ {print $1,$2,$3,$4}' >&2 || true
      done
    fi
    return 1
  fi
}
plan() {
  infra plan || return 1
  jq -c '.data.summary' result
  digest=$(jq -er '.data.reviewedPlanDigest' result)
}
apply() { infra apply --yes --expect-plan "$digest"; }
plan
if [[ $mode == production ]]; then production_test; exit; fi
if [[ $mode == order* ]]; then order_test; exit; fi
if [[ $mode == api ]]; then
  api_test
  exit
fi
if [[ $mode == metal-plan ]]; then
  jq -e '.data.summary.create==10' result >/dev/null
  exit
fi
if [[ $mode == qemu-plan ]]; then
  jq -e '.data.summary.create==6' result >/dev/null
  exit
fi
count=10
if [[ $mode == qemu ]]; then count=6; fi
jq -e --argjson n "$count" '.data.summary.create==$n' result >/dev/null
refuse() {
  if "$@" >"$work/refused" 2>&1; then echo "Unexpected success" >&2; exit 1; fi
}
if [[ $mode == fixture ]]; then
  refuse infra apply --yes --expect-plan "sha256:$(printf '0%.0s' {1..64})"
  [[ ! -e observed/events ]]
  for step in install-cp01 etcd-cluster; do
    touch "observed/crash-$step"
    refuse apply
    [[ $(grep -cx "$step" observed/events) == 1 ]]
    plan
    refuse apply
    [[ $(grep -cx "$step" observed/events) == 1 ]]
    case $step in
      install-*) name=install_cp01 ;;
      etcd-*) name=quorum ;;
    esac
    addr=$(cue export . -e "infrastructure.resources.$name.type" --out text)
    attrs=$(cue export . -e "infrastructure.resources.$name.configuration" |jq -c .)
    if [[ $name == quorum ]]; then
      touch observed/learner
      refuse infra import "$addr.$name" "$attrs"
      unlink observed/learner
      refuse infra import "$addr.$name" "$(jq -c '.cluster_ca=("0"*64)' <<<"$attrs")"
    fi
    infra import "$addr.$name" "$attrs"
    echo "Verified $step imported after lost acknowledgement"
    plan
  done
fi
apply
plan
jq -e --argjson n "$count" '.data.summary.unchanged==$n' result >/dev/null
if [[ $mode == qemu ]]; then qemu_evidence; fi
apply
if [[ $mode == fixture ]]; then
  [[ $(wc -l <observed/events) == 10 ]]
  echo drift >observed/cilium-cluster
  plan
  jq -e '.data.summary.update==1 and any(.data.changes[];.address=="cloud_cilium.cilium" and .action=="update")' result >/dev/null
  apply
  plan
  jq -e '.data.summary.unchanged==10' result >/dev/null
  [[ $(wc -l <observed/events) == 11 && $(grep -cx cilium-cluster observed/events) == 2 ]]
  touch observed/unreachable
  refuse infra plan
  unlink observed/unreachable
  sed -i 's/DISPOSABLE-/CHANGED-/g' env.cue
  plan
  jq -e '.data.summary.replace==6' result >/dev/null
  refuse apply
  [[ $(wc -l <observed/events) == 11 ]]
fi
