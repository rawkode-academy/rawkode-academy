#!/usr/bin/env bash
source ops/common.sh "$1"
: "${KUBE_CA_FILE:?Trusted public Kubernetes CA PEM required}"
# Re-encode only the public certificate. Never read privileged cluster credentials.
ca=$(openssl x509 -in "$KUBE_CA_FILE" -outform PEM | openssl base64 -A)
mkdir -p "$HOME/.kube"
path="$HOME/.kube/rawkode-cloud-$slot"
cue export ./render -t slot="$slot" -t ca="$ca" -e kubeconfig --out yaml >"$tmp/login"
( set -o noclobber; cat "$tmp/login" >"$path" )
echo "KUBECONFIG=$path kubectl auth whoami"
