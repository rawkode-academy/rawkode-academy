# The recovery host manages a separate, dedicated Linux host. No Talos
# credentials, private keys or shared secrets cross this SSH connection.
edge_connect() {
  local gw=$REVIEWED_GATEWAY_IP key="$HOME/.ssh/rawkode-warpgate"
  [[ $gw == "$(cue export ./render -e '#ApprovedSources.gateway' --out text)" ]]
  protected_file "$key"
  ssh-keyscan -T 8 -t ed25519 "$gw" >"$tmp/host" 2>/dev/null
  [[ $(ssh-keygen -E sha256 -lf "$tmp/host" | awk '{print $2}') == "$REVIEWED_HOST_KEY" ]]
  edge_ssh=(ssh -F /dev/null -o ConnectTimeout=10 -o BatchMode=yes -o IdentitiesOnly=yes
    -o StrictHostKeyChecking=yes -o UserKnownHostsFile="$tmp/host" -o GlobalKnownHostsFile=/dev/null
    -o ForwardAgent=no -o ClearAllForwardings=yes -i "$key" "root@$gw")
}
edge_preflight() {
  edge_connect
  [[ $ca =~ ^[0-9a-f]{64}$ ]]
  cat ops/warpgate-install.sh ops/warpgate-host.sh | timeout 30 "${edge_ssh[@]}" "bash -se -- probe $ca"
}
edge_reconcile() {
  edge_connect
  local dir="$tmp/edge" state
  mkdir "$dir"
  cue export ./render -e resources --out text >"$dir/resources.yaml"
  cue export ./render -e warpgate >"$dir/fragment.json"
  kubectl config view --raw --minify -o jsonpath='{.clusters[0].cluster.certificate-authority-data}' |
    base64 -d | openssl x509 -outform PEM >"$dir/kubernetes.crt"
  cp ops/{warpgate-start.sh,warpgate-install.sh,rawkode-warpgate.service,warpgate-host.sh} "$dir/"
  printf '%s\n' "$ca" >"$dir/owner"
  printf '%s\n' "$REVIEWED_REVISION" >"$dir/revision"
  [[ $action == read || $action == preflight || $action == apply ]]
  state=$(tar -C "$dir" -cf - . | timeout 360 "${edge_ssh[@]}" \
    "set -eu; umask 077; d=\$(mktemp -d); trap 'rm -rf -- \"\$d\"' EXIT; cd \"\$d\"; tar -xf -; bash warpgate-host.sh $action")
  case $action/$state in
    apply/applied|preflight/absent|preflight/ready|preflight/drift|read/ready|read/drift|read/absent) status "$state" ;;
  esac
  exit 1
}
