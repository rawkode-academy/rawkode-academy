#!/usr/bin/env bash
# Render the Cilium manifest that Talos applies while it bootstraps.
set -euo pipefail
helm template cilium cilium --repo https://helm.cilium.io --version 1.20.6 \
  --namespace kube-system --values manifests/cilium-values.yaml \
  --api-versions gateway.networking.k8s.io/v1/GatewayClass > manifests/cilium.yaml
