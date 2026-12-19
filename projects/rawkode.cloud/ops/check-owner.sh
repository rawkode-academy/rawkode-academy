#!/usr/bin/env bash
# Read only, for a deployment that has previously reached quorum. Recheck
# before Kubernetes operations too, including after interrupted bootstrap.
set -euo pipefail
expected=$1
source ops/common.sh cp01
protected_file "$ledger/talos-secrets.yaml"
TALOS_SECRETS_YAML=$(cat "$ledger/talos-secrets.yaml")
talos_access
actual=$(cue export yaml: "$TALOSCONFIG" | jq -er '.contexts[.context].ca' |
  base64 -d | openssl x509 -outform DER | sha256sum | cut -d' ' -f1)
[[ $expected == "$actual" ]]
export KUBECONFIG="$tmp/kubeconfig"
talosctl kubeconfig --merge=false "$KUBECONFIG"
kubectl config set-cluster "$(kubectl config view --minify -o jsonpath='{.clusters[0].name}')" --server="https://$ip:6443" >/dev/null
python3 -I ops/platform.py ownership
