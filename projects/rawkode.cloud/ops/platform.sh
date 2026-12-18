#!/usr/bin/env bash
source ops/common.sh "${CONTROL_PLANE:-cp01}"
confirm
: "${ESO_CLIENT_ID:?Missing workload reader ID}" "${ESO_CLIENT_SECRET:?Missing workload reader secret}"
operator_access
gateway=$(jq -r .versions.gatewayAPI <<<"$fleet")
curl -fsSL "https://github.com/kubernetes-sigs/gateway-api/releases/download/$gateway/experimental-install.yaml" \
  -o "$tmp/gateway.yaml"
kubectl apply --server-side -f "$tmp/gateway.yaml"
cue export ./render -e cilium --out yaml >"$tmp/cilium.yaml"
helm upgrade --install cilium cilium --repo https://helm.cilium.io \
  --version "$(jq -r .versions.cilium <<<"$fleet")" -n kube-system -f "$tmp/cilium.yaml"
kubectl -n kube-system rollout status daemonset/cilium --timeout=10m
flux install --version="$(jq -r .versions.flux <<<"$fleet")"
cue export ./render -e bootstrap | kubectl apply --server-side -f -
kubectl -n flux-system wait --for=condition=Ready kustomization.kustomize.toolkit.fluxcd.io/bootstrap --timeout=12m
kubectl -n flux-system wait --for=condition=Ready helmrelease/external-secrets --timeout=10m
printf '%s' "$ESO_CLIENT_ID" >"$tmp/clientId"
printf '%s' "$ESO_CLIENT_SECRET" >"$tmp/clientSecret"
kubectl -n external-secrets create secret generic infisical-universal-auth \
  --from-file="$tmp/clientId" --from-file="$tmp/clientSecret" --dry-run=client -o yaml |
  kubectl apply --server-side -f -
cue export ./render -e store | kubectl apply --server-side -f -
kubectl wait --for=condition=Ready clustersecretstore/infisical --timeout=3m
