# Shared operator settings. Commands run from projects/rawkode.cloud.
set -euo pipefail
umask 077
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
die() { echo "$*" >&2; exit 1; }
# Never pass cluster PKI or workload credentials through to unrelated CLIs.
export -n TALOS_SECRETS_YAML ESO_CLIENT_ID ESO_CLIENT_SECRET
fleet=$(cue export ./model -e production)
deployment=$(cue export ./model -e deployment | jq -c '.production // empty')
ledger="$HOME/.local/state/rawkode-cloud"
protected_file() {
  [[ -f $1 && ! -L $1 && -O $1 && -s $1 && $(stat -c %a "$1") == 600 ]]
}

slot=${1:-cp01}
read -r name ip dns < <(jq -er --arg k "$slot" '.nodes[$k] | select(.) | [.name,.ip,.dns] | @tsv' <<<"$fleet") || die "Unknown slot"
project=$(jq -r .project <<<"$fleet")
zone=$(jq -r .zone <<<"$fleet")
version=$(jq -r .versions.talos <<<"$fleet")
confirm() { [[ ${CONFIRM_SERVER:-} == "$name" ]] || die "Set CONFIRM_SERVER=$name for this operation"; }

# Require one exact match and prove the VLAN and IPAM reservation belong to
# this server. Treat an empty, ambiguous or stale attachment as a hard failure.
inventory() {
  local receipt=""
  if [[ -n $deployment ]]; then
    receipt="$ledger/order-$slot.verified"
    protected_file "$receipt" || die "Missing verified allocation for $slot"
    order=$(jq -ce --arg k "$slot" --arg offer "$(jq -r .offerID <<<"$deployment")" '
      .intent.attributes | select(.SLOT==$k and .OFFER_ID==$offer) |
      {offerID:.OFFER_ID,networkID:.NETWORK_ID,ipamID:.IPAM_ID}' "$receipt")
  else
    order=$(cd ../../infrastructure/rawkode-cloud && cue export . -e _orders | jq -ce --arg slot "$slot" '.[$slot] // error("no reviewed order")')
  fi
  local offer addr network
  offer=$(jq -r .offerID <<<"$order")
  network=$(jq -r .networkID <<<"$order")
  addr=$(jq -r .ipamID <<<"$order")
  server=$(scw baremetal server list zone="$zone" project-id="$project" name="$name" -o json |
    jq -ce --arg n "$name" --arg p "$project" --arg o "$offer" '
      map(select(.name==$n and .project_id==$p)) |
      if length==1 and .[0].protected and .[0].offer_id==$o then .[0] else error("check server identity and protection") end')
  id=$(jq -er '.id | select(test("^[0-9a-f-]{36}$"))' <<<"$server")
  if [[ -n $receipt ]]; then
    jq -e --argjson live "$server" '.server==$live.id and (.intent.tag as $tag |
      ($live.tags|sort)==(["rawkode-cloud",.intent.attributes.SLOT,$tag]|sort))' "$receipt" >/dev/null
  fi
  vlan=$(scw baremetal private-network list zone="$zone" server-id="$id" private-network-id="$network" -o json |
    jq -er --arg id "$id" --arg net "$network" --arg ipam "$addr" '
      map(select(.server_id==$id and .private_network_id==$net and .status=="attached" and (.ipam_ip_ids | index($ipam)))) |
      select(length==1) | .[0].vlan | select(type=="number" and floor==. and .>=1 and .<=4094)') || die "No unique attached VLAN"
  scw ipam ip list region="$(jq -r .region <<<"$fleet")" project-id="$project" private-network-id="$network" -o json |
    jq -e --arg id "$addr" --arg ip "$ip" 'map(select(.id==$id and (.address|split("/")[0])==$ip)) | length==1' >/dev/null || die "IPAM mismatch"
  if [[ -n ${REVIEWED_SERVER_ID:-} ]]; then
    [[ $id == "$REVIEWED_SERVER_ID" && $vlan == "$REVIEWED_VLAN" && $ip == "$REVIEWED_PRIVATE_IP" ]] || die "Server identity changed"
  fi
}

generate() {
  printf '%s\n' "${TALOS_SECRETS_YAML:?Missing Talos secrets bundle}" >"$tmp/secrets.yaml"
  talosctl gen config "$(jq -r .name <<<"$fleet")" "$(jq -r .api <<<"$fleet")" \
    --talos-version "$version" --kubernetes-version "$(jq -r .versions.kubernetes <<<"$fleet")" \
    --with-secrets "$tmp/secrets.yaml" --with-docs=false --with-examples=false "$@"
}

# Never reuse installer images from the previous extension set. Bind each
# cached image to the actual schematic inputs, including the private VLAN.
image_path() {
  cue export ./render -e '#ApprovedSources' >/dev/null || die "Review gateway and recovery sources first"
  cue export ./render -t slot="$slot" -t vlan="$vlan" -e schematic --out yaml >"$tmp/schematic.yaml"
  artifact=".tmp/$id-$vlan-$version-$(sha256sum "$tmp/schematic.yaml" | cut -d' ' -f1)"
}

machine() {
  cue export ./render -t slot="$slot" -t vlan="$vlan" -e patch --out text >"$tmp/patch.yaml"
  generate -t controlplane -o "$tmp/node.yaml" \
    --install-image "factory.talos.dev/metal-installer/$schematic:$version" \
    --config-patch '{"apiVersion":"v1alpha1","kind":"HostnameConfig","$patch":"delete"}' \
    --config-patch @"$tmp/patch.yaml"
  talosctl validate --mode metal --config "$tmp/node.yaml"
}

# Never target a workstation's current context. Alternate slots work for
# privileged recovery via CONTROL_PLANE=cp02 or cp03.
talos_access() {
  export TALOSCONFIG="$tmp/talosconfig"
  generate -t talosconfig -o "$TALOSCONFIG"
  talosctl config endpoint "$ip"
  talosctl config node "$ip"
}
operator_access() {
  talos_access
  export KUBECONFIG="$tmp/kubeconfig"
  talosctl kubeconfig --merge=false "$KUBECONFIG"
  kubectl config set-cluster "$(kubectl config view --minify -o jsonpath='{.clusters[0].name}')" --server="https://$ip:6443" >/dev/null
}
