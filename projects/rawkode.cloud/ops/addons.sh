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
cilium=$(jq -er .versions.cilium <<<"$fleet")
current=$(get_record)
if [[ -n $current ]]; then
  jq -e --arg ca "$ca" '.data.owner==$ca' <<<"$current"
else
  # Never take over a preexisting installation just because state was lost.
  existing=$(kubectl -n kube-system get daemonset cilium --ignore-not-found -o name)
  [[ -z $existing ]]
fi
if [[ $action != apply ]]; then
  if [[ -z $current ]]; then status absent; fi
  if ! jq -e --arg rev "$REVIEWED_REVISION" '.data.revision==$rev' <<<"$current"; then status drift; fi
  if cilium_health; then status ready; fi
  status drift
fi
put_record pending
cue export ./render -e cilium --out yaml >"$tmp/cilium.yaml"
[[ $cilium == 1.20.6 ]]
curl -fsSL --connect-timeout 10 --max-time 120 --retry 2 "https://helm.cilium.io/cilium-$cilium.tgz" -o "$tmp/cilium.tgz"
echo "f7039072dc5b78e038aa6327deb37f6e74f9a0a659b9a2113e9616aab750d46a  $tmp/cilium.tgz" | sha256sum --check
helm upgrade --install cilium "$tmp/cilium.tgz" \
  --version "$cilium" -n kube-system -f "$tmp/cilium.yaml"
kubectl -n kube-system rollout status daemonset/cilium --timeout=10m
kubectl wait node --all --for=condition=Ready --timeout=10m
for ((attempt=0;attempt<90;attempt++)); do
  if ready_nodes; then break; fi
  sleep 3
done
cilium_health
put_record "$REVIEWED_REVISION"
status applied
