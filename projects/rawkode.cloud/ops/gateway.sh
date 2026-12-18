# Gateway API CRDs are reconciled against the authenticated API server.
gateway=$(jq -er .versions.gatewayAPI <<<"$fleet")
manifest="$tmp/gateway.yaml"
gzip -dc "third_party/gateway-api/$gateway.yaml.gz" >"$manifest"
printf '%s  %s\n' "$REVIEWED_REVISION" "$manifest" | sha256sum -c -
# Every bundled CRD must report the selected release.
awk -v v="$gateway" '/gateway.networking.k8s.io\/bundle-version:/ {if ($2 != v) exit 1; n++} END {if (n != 12) exit 1}' "$manifest"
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
