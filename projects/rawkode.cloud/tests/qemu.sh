# Source only from lab.sh on a dedicated, isolated Linux host. The hypervisor
# supplies blank machines in maintenance. Cuenv owns every machine config,
# the sole bootstrap, Gateway API CRDs and Cilium. No external identity.
if [[ $mode == qemu ]]; then
  for device in /dev/kvm /dev/net/tun; do
    [[ -r $device && -w $device ]] || { echo "QEMU requires access to $device" >&2; exit 1; }
  done
  [[ ${ISOLATED_QEMU_LAB:-} == 10.5.0.0/24 ]] || { echo 'Confirm an isolated, unused 10.5.0.0/24' >&2; exit 1; }
  for tool in qemu-system-x86_64 helm ip; do command -v "$tool" >/dev/null; done
  [[ $(talosctl version --client --short | tail -1) == 'Talos v1.13.14' ]]
  [[ -z $(ip route show match 10.5.0.0/24 | grep -v '^default' || true) ]]
fi
cp "$src"/ops/{resource,gateway,addons,pin}.sh "$src/ops/platform.py" ops/
cp -r "$src/third_party" .
mkdir render
cp "$src"/render/cilium.cue render/
(cd "$src" && cue export ./model -e production.versions) >versions
sed -i '/^  resources:_graph.resources$/d' env.cue
cat >>env.cue <<'CUE'
_graph:nodes:{for i,k in ["1","2","3"] {"cp0\(k)":{name:"lab-cp0\(k)",ip:"10.5.0.\(i+2)"}}}
CUE
cue export . -e _graph.nodes | jq --slurpfile v versions '{nodes:.,versions:$v[0]}' >fleet
patch='{"cluster":{"allowSchedulingOnControlPlanes":true,"network":{"cni":{"name":"none"}},"proxy":{"disabled":true}}}'
export TALOSCONFIG="$work/controller"
if [[ $mode == qemu ]]; then
  vm="cuenv-$(openssl rand -hex 4)"
  talosctl cluster create qemu --name "$vm" --state "$work/vms" --cidr 10.5.0.0/24 \
    --presets iso,maintenance --controlplanes 3 --workers 0 --talosconfig-destination "$TALOSCONFIG" \
    --talos-version v1.13.14 --kubernetes-version 1.36.8 --config-patch "$patch"
  source "$src/tests/console.sh"
  sed -i '/enrollment:verified:/d' env.cue
  for i in 1 2 3; do
    log="$work/vms/$vm/$vm-controlplane-$i.log"
    pin=$(console_pin "$log" "10.5.0.$((i+1)):50000")
    printf '_graph:admission:enrollment:verified:cp0%d:"%s"\n' "$i" "$pin" >>env.cue
    echo "Verified VM $i maintenance key against its own serial console"
  done
else
  talosctl gen config lab https://10.5.0.2:6443 --talos-version v1.13.14 \
    --kubernetes-version 1.36.8 --install-disk /dev/vda --config-patch "$patch"
  cp talosconfig controller
fi
ca=$(cue export yaml: "$TALOSCONFIG" | jq -er '.contexts[.context].ca' |
  base64 -d | openssl x509 -outform DER | sha256sum | cut -d' ' -f1)
echo "_graph:admission:clusterCA:\"$ca\"" >>env.cue
# The blank VM already has an ISO. Drop the metal-only tasks and the
# external Infisical deployment from this disposable graph.
cue export . -e _graph.resources | jq -c '
  del(.install_cp01,.install_cp02,.install_cp03,.platform) |
  del(.machine_cp01.dependsOn,.machine_cp02.dependsOn,.machine_cp03.dependsOn)' >vm-resources.json
printf 'infrastructure:resources:%s\n' "$(cat vm-resources.json)" >>env.cue
cat >ops/common.sh <<'ADAPTER'
umask 077
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
fleet=$(cat fleet)
slot=$1
name=$(jq -er --arg s "$slot" '.nodes[$s].name' <<<"$fleet")
ip=$(jq -er --arg s "$slot" '.nodes[$s].ip' <<<"$fleet")
version=$(jq -er .versions.talos <<<"$fleet")
talos_access() {
  printf '%s %s %s %s\n' "$(date -u +%T)" "$kind" "$action" "$slot" >>"$PWD/observations"
  export TALOSCONFIG="$tmp/talosconfig"
  cp controller "$TALOSCONFIG"
  talosctl config endpoint "$ip"
  talosctl config node "$ip"
}
ADAPTER
cat >ops/hardware.sh <<'ADAPTER'
[[ $kind == machine ]]
case $action in
  read) authenticated && status ready ;;
  preflight)
    if authenticated; then status ready; fi
    for ((attempt=0;attempt<90;attempt++)); do
      if maintenance; then status absent; fi
      sleep 3
    done ;;
  apply)
    maintenance
    talosctl machineconfig patch controlplane.yaml \
      --patch '{"apiVersion":"v1alpha1","kind":"HostnameConfig","$patch":"delete"}' \
      --patch "{\"apiVersion\":\"v1alpha1\",\"kind\":\"HostnameConfig\",\"hostname\":\"$name\"}" \
      --output "$tmp/config.yaml"
    source ops/pin.sh
    apply_pinned "$tmp/config.yaml"
    status applied ;;
esac
exit 1
ADAPTER
qemu_evidence() {
  talosctl -e 10.5.0.2 -n 10.5.0.2 etcd members
  export KUBECONFIG="$work/kube"
  talosctl -e 10.5.0.2 -n 10.5.0.2 kubeconfig --merge=false "$KUBECONFIG"
  kubectl get nodes -o wide
  kubectl -n kube-system get daemonset cilium
}
