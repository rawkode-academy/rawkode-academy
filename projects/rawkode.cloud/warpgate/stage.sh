#!/usr/bin/env bash
# Collect the files the Warpgate host needs. They hold no secrets.
# Usage: stage.sh <kubernetes-ca.crt> <new output directory>
set -euo pipefail
umask 077
ca=${1:?path to the Kubernetes CA certificate} out=${2:?new output directory}
here=$(cd "$(dirname "$0")" && pwd)
openssl x509 -in "$ca" -noout -ext basicConstraints 2>/dev/null | grep -q 'CA:TRUE' ||
  { echo "$ca is not a CA certificate" >&2; exit 1; }
mkdir "$out"
cp "$here"/{fragment.json,resources.yaml,rawkode-warpgate.service,warpgate-host.sh,warpgate-install.sh,warpgate-start.sh} "$out/"
openssl x509 -in "$ca" -out "$out/kubernetes.crt"
openssl x509 -in "$ca" -outform DER | sha256sum | cut -d' ' -f1 >"$out/owner"
echo 10.77.0.10 >"$out/gateway-ip"
