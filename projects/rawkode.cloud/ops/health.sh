#!/usr/bin/env bash
source ops/common.sh "${CONTROL_PLANE:-cp01}"
operator_access
talosctl etcd members
talosctl health --control-plane-nodes "$(jq -r '[.nodes[].ip]|join(",")' <<<"$fleet")" \
  --k8s-endpoint "https://$ip:6443" --wait-timeout 5m
kubectl get nodes -o json | jq -e --argjson expected "$(jq .nodes <<<"$fleet")" '
  [.items[] | select(any(.status.conditions[]; .type=="Ready" and .status=="True"))
    | {name:.metadata.name,ip:(.status.addresses[] | select(.type=="InternalIP") | .address)}] as $ready |
  (.items|length)==($expected|length) and
  ($ready|sort) == ([$expected[] | {name,ip}]|sort)' >/dev/null || die "Expected all three named nodes Ready on their reserved IPs"
kubectl -n kube-system rollout status daemonset/cilium --timeout=2m
source ops/flux.sh
if [[ -n $deployment ]]; then
  REVIEWED_SOURCE_DIGEST=$(jq -er .platformDigest <<<"$deployment")
else
  REVIEWED_SOURCE_DIGEST=$(cue export . -e infrastructure.resources.platform.configuration.source_digest --out text)
fi
platform_health || die "The reviewed Flux revision is not healthy. Do not commission Warpgate."
