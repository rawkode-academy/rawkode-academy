#!/usr/bin/env bash
# Local profile creation only. No provisioning identity or private route required.
set -euo pipefail
umask 077
mkdir -p "$HOME/.kube"
path="$HOME/.kube/rawkode-cloud-production"
profile=$(cue export ./render -e kubeconfig --out yaml)
( set -o noclobber; printf '%s\n' "$profile" >"$path" )
echo 'KUBECONFIG="$HOME/.kube/rawkode-cloud-production" kubectl auth whoami'
