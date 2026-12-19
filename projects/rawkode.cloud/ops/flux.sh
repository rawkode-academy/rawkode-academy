flux_health() {
  local obj url
  url=$(jq -er .gitops <<<"$fleet") || return 1
  {
    for obj in ocirepository/bootstrap kustomization.kustomize.toolkit.fluxcd.io/bootstrap helmrelease/external-secrets; do
      kubectl --request-timeout=10s -n flux-system get "$obj" -o json || exit 1
    done
  } | jq -se --arg url "$url" --arg digest "sha256:$REVIEWED_SOURCE_DIGEST" -f ops/flux-health.jq >/dev/null
}
platform_health() {
  flux_health &&
    kubectl get clustersecretstore/infisical -o json |
      jq -e 'any(.status.conditions[]; .type=="Ready" and .status=="True")' &&
    flux check
}
