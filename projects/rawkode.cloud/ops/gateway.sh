# Gateway API CRDs are reconciled against the authenticated API server.
manifest=".tmp/gateway-$REVIEWED_REVISION.yaml"
if [[ ! -f $manifest ]]; then
  gateway=$(jq -er .versions.gatewayAPI <<<"$fleet")
  curl --max-time 90 -fsSL "https://github.com/kubernetes-sigs/gateway-api/releases/download/$gateway/experimental-install.yaml" -o "$tmp/gateway"
  printf '%s  %s\n' "$REVIEWED_REVISION" "$tmp/gateway" | sha256sum -c -
  mv "$tmp/gateway" "$manifest"
fi
printf '%s  %s\n' "$REVIEWED_REVISION" "$manifest" | sha256sum -c -
if [[ $action == apply ]]; then
  kubectl apply --server-side --field-manager=rawkode-cloud -f "$manifest"
  status applied
fi
if kubectl diff --server-side --field-manager=rawkode-cloud -f "$manifest"; then
  status ready
else
  code=$?
  [[ $code == 1 ]] || exit "$code"
  status drift
fi
