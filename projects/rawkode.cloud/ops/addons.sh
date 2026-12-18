# Only enter after obtaining a kubeconfig through the pinned Talos CA.
# Mark ownership before the first write, then record the revision after health.
record="rawkode-cloud-$kind"
get_record() {
  kubectl -n kube-system get configmap "$record" --ignore-not-found -o json
}
put_record() {
  kubectl -n kube-system create configmap "$record" --from-literal=owner="$ca" \
    --from-literal=revision="$1" --dry-run=client -o yaml |
    kubectl apply --server-side --field-manager=rawkode-cloud -f -
}
ready_nodes() {
  kubectl get nodes -o json |
    jq -e --argjson expected "$(jq .nodes <<<"$fleet")" '
      [.items[] | select(any(.status.conditions[]; .type=="Ready" and .status=="True"))
        | {name:.metadata.name,ip:(.status.addresses[] | select(.type=="InternalIP") | .address)}] as $ready |
      (.items|length)==3 and ($ready|sort) == ([$expected[] | {name,ip}]|sort)'
}
cilium_health() {
  local daemon
  daemon=$(kubectl -n kube-system get daemonset cilium --ignore-not-found -o json) || exit 1
  [[ -n $daemon ]] &&
    jq -e '.status.desiredNumberScheduled==3 and .status.numberReady==3 and
      .status.updatedNumberScheduled==3 and .status.observedGeneration==.metadata.generation' <<<"$daemon" &&
    helm list -n kube-system --filter '^cilium$' -o json |
      jq -e --arg v "$cilium" 'length==1 and .[0].status=="deployed" and .[0].chart==("cilium-"+$v)' &&
    helm get values cilium -n kube-system -o json |
      jq -e --argjson desired "$(cue export ./render -e cilium)" '.==$desired' &&
    ready_nodes
}
platform_health() {
  local obj
  for obj in ocirepository/bootstrap kustomization.kustomize.toolkit.fluxcd.io/bootstrap helmrelease/external-secrets clustersecretstore/infisical; do
    kubectl -n flux-system get "$obj" -o json |
      jq -e --arg digest "sha256:$REVIEWED_SOURCE_DIGEST" '
        any(.status.conditions[]; .type=="Ready" and .status=="True") and
        (.kind!="OCIRepository" or (.spec.ref.digest==$digest and (.status.artifact.revision|endswith($digest))))' || return 1
  done
  flux check
}
cilium=$(jq -er .versions.cilium <<<"$fleet")
flux_version=$(jq -er .versions.flux <<<"$fleet")
current=$(get_record)
if [[ -n $current ]]; then
  jq -e --arg ca "$ca" '.data.owner==$ca' <<<"$current"
else
  # Never take over a preexisting installation just because state was lost.
  case $kind in
    cilium) existing=$(kubectl -n kube-system get daemonset cilium --ignore-not-found -o name) ;;
    platform) existing=$(kubectl get namespace flux-system --ignore-not-found -o name) ;;
  esac
  [[ -z $existing ]]
fi
if [[ $action != apply ]]; then
  if [[ -z $current ]]; then status absent; fi
  if ! jq -e --arg rev "$REVIEWED_REVISION" '.data.revision==$rev' <<<"$current"; then status drift; fi
  if [[ $kind == cilium ]]; then
    if cilium_health; then status ready; fi
  elif platform_health; then
    status ready
  fi
  status drift
fi
case $kind in
  cilium)
    put_record pending
    cue export ./render -e cilium --out yaml >"$tmp/cilium.yaml"
    helm upgrade --install cilium cilium --repo https://helm.cilium.io \
      --version "$cilium" -n kube-system -f "$tmp/cilium.yaml"
    kubectl -n kube-system rollout status daemonset/cilium --timeout=10m
    kubectl wait node --all --for=condition=Ready --timeout=10m
    for ((attempt=0;attempt<90;attempt++)); do
      if ready_nodes; then break; fi
      sleep 3
    done
    cilium_health ;;
  platform)
    : "${ESO_CLIENT_ID:?}" "${ESO_CLIENT_SECRET:?}"
    put_record pending
    flux install --version="$flux_version"
    cue export ./render -e bootstrap |
      jq --arg hash "sha256:$REVIEWED_SOURCE_DIGEST" '.items[0].spec.ref={digest:$hash}' |
      kubectl apply --server-side -f -
    kubectl -n flux-system wait --for=condition=Ready kustomization.kustomize.toolkit.fluxcd.io/bootstrap --timeout=12m
    kubectl -n flux-system wait --for=condition=Ready helmrelease/external-secrets --timeout=10m
    printf '%s' "$ESO_CLIENT_ID" >"$tmp/clientId"
    printf '%s' "$ESO_CLIENT_SECRET" >"$tmp/clientSecret"
    kubectl -n external-secrets create secret generic infisical-universal-auth \
      --from-file="$tmp/clientId" --from-file="$tmp/clientSecret" --dry-run=client -o yaml |
      kubectl apply --server-side -f -
    cue export ./render -e store | kubectl apply --server-side -f -
    kubectl wait --for=condition=Ready clustersecretstore/infisical --timeout=3m
    platform_health ;;
esac
put_record "$REVIEWED_REVISION"
status applied
