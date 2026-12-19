#!/usr/bin/env bash
# Private adapter for the local provider. Only status words reach the RPC.
set -euo pipefail
exec 3>&1 >/dev/null
kind=$1 action=$2
source ops/common.sh "${REVIEWED_SLOT:-cp01}"
status() { printf '%s\n' "$1" >&3; exit 0; }
[[ $(talosctl version --client --short | tail -1) == "Talos $version" ]]
# In the shared Scaleway project only this local adapter reads the mounted
# PKI. Registry plugins never receive Talos, ESO or Warpgate credentials.
if [[ -n ${deployment:-} ]]; then
  [[ -d $ledger && -O $ledger && ! -L $ledger && $(stat -c %a "$ledger") == 700 ]]
  [[ $(cat "$ledger/authority") == "$project" ]]
  protected_file "$ledger/talos-secrets.yaml"
  TALOS_SECRETS_YAML=$(cat "$ledger/talos-secrets.yaml")
fi
talos_access
jq -e '(.nodes|length)==3 and ([.nodes[].ip]|unique|length)==3' <<<"$fleet"
ca=$(cue export yaml: "$TALOSCONFIG" | jq -er '.contexts[.context].ca' |
  base64 -d | openssl x509 -outform DER | sha256sum | cut -d' ' -f1)
[[ $ca == "$REVIEWED_CLUSTER_CA" ]]

# Positive responses only. A timeout or an authentication error is never
# evidence of a blank disk, a maintenance endpoint or an empty quorum.
maintenance() {
  timeout 15 talosctl get machinestatus machine --insecure -n "$ip" -e "$ip" -o json |
    jq -e '.spec.stage=="maintenance"' >/dev/null
}
authenticated() {
  timeout 15 talosctl get hostnamestatus hostname -o json |
    jq -e --arg n "$name" '.spec.hostname==$n' >/dev/null &&
    timeout 15 talosctl version | awk -v v="$version" '$1=="Tag:" {tag=$2} END {exit tag!=v}'
}
members() {
  local expected actual
  expected=$(jq -r '.nodes[].ip' <<<"$fleet" | sort) || return 1
  actual=$(timeout 20 talosctl etcd members |
    awk 'NR>1 { if ($NF!="false" || $(NF-2)!~/^https:\/\/[0-9.]+:2380$/) exit 1
          peer=$(NF-2);sub(/^https:\/\//,"",peer);sub(/:2380$/,"",peer);print peer }' | sort) || return 1
  [[ $actual == "$expected" ]]
}
fresh_quorum() {
  local peer contents peers
  peers=$(jq -er '.nodes[].ip' <<<"$fleet") || return 1
  while read -r peer; do
    timeout 15 talosctl -n "$peer" -e "$peer" service |
      awk '$2=="etcd" && $3=="Preparing" {ok++} END {exit ok!=1}' || return 1
    contents=$(timeout 15 talosctl -n "$peer" -e "$peer" ls /var/lib/etcd) || return 1
    [[ $(sed '/^NODE[[:space:]]*NAME$/d' <<<"$contents") == . ]] || return 1
  done <<<"$peers"
}
case $kind in
  preflight)
    [[ -n ${deployment:-} ]]
    for tool in scw ssh ssh-keyscan ssh-keygen curl zstd openssl kubectl helm python3; do
      command -v "$tool" >/dev/null
    done
    scw version | grep -Eq '(^|[[:space:]])v?2[.]69[.]0([[:space:]]|$)'
    [[ $(kubectl version --client -o json | jq -r .clientVersion.gitVersion) == v1.36.0 ]]
    [[ $(helm version --template '{{.Version}}') == v3.19.0 ]]
    python3 -I ops/platform.py render
    source ops/edge.sh
    bash ops/fleet.sh
    edge_preflight
    case $action in
      preflight) status absent ;;
      apply) status applied ;;
      read) status ready ;;
    esac ;;
  install|machine)
    [[ $ip == "$REVIEWED_PRIVATE_IP" && $REVIEWED_ISOLATION == external-acl-confirmed ]]
    source ops/hardware.sh
    ;;
  etcd)
    [[ $REVIEWED_APPROVAL == initialize-empty-quorum ]]
    case $action in
      read) members && status ready; exit 1 ;;
      preflight)
        if members; then status ready; fi
        for ((attempt=0;attempt<90;attempt++)); do
          if fresh_quorum; then status absent; fi
          sleep 3
        done
        exit 1 ;;
      apply)
        fresh_quorum
        talosctl bootstrap
        status applied ;;
    esac ;;
  gateway|cilium|platform|warpgate)
    [[ $(kubectl version --client -o json | jq -r .clientVersion.gitVersion) == v1.36.0 ]]
    case $kind in
      cilium|platform|warpgate) [[ $(helm version --template '{{.Version}}') == v3.19.0 ]] ;;
    esac
    export KUBECONFIG="$tmp/kubeconfig"
    if [[ $action == preflight ]]; then
      for ((attempt=0;attempt<90;attempt++)); do
        if timeout 15 talosctl kubeconfig --force --merge=false "$KUBECONFIG" &&
             kubectl --request-timeout=8s get --raw=/readyz; then break; fi
        sleep 3
      done
    else
      talosctl kubeconfig --merge=false "$KUBECONFIG"
    fi
    kubectl config set-cluster "$(kubectl config view --minify -o jsonpath='{.clusters[0].name}')" --server="https://$ip:6443"
    kubectl --request-timeout=10s get --raw=/readyz
    case $kind in
      gateway|cilium) python3 -I ops/platform.py ownership ;;
      platform)
        state=$(python3 -I ops/platform.py "$action" "$REVIEWED_REVISION" "$ca")
        status "$state" ;;
      warpgate)
        state=$(python3 -I ops/platform.py verify "$REVIEWED_PLATFORM_REVISION" "$ca")
        if [[ $state != ready ]]; then
          [[ $action == read ]] && status drift
          exit 1
        fi
        source ops/edge.sh
        edge_reconcile
        exit 1 ;;
    esac
    if [[ $kind == gateway ]]; then source ops/gateway.sh; fi
    source ops/addons.sh
    ;;
esac
exit 1
