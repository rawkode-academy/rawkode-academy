# Called after Talos CA, hostname and server version verification. Compare
# current and persisted config. No machine secrets enter state or diagnostics.
projection() {
  cue export --list yaml: - 2>/dev/null |
    jq -ceS '
      (map(select(.version=="v1alpha1" and .machine!=null)) | select(length==1) | .[0]) as $m |
      {install:($m.machine.install|{disk,image,wipe,diskSelector}),
       nodeIP:$m.machine.kubelet.nodeIP, sans:$m.machine.certSANs,
       network:$m.machine.network, controlPlane:$m.cluster.controlPlane.endpoint,
       cni:$m.cluster.network.cni, proxy:$m.cluster.proxy.disabled,
       apiSANs:$m.cluster.apiServer.certSANs, etcd:$m.cluster.etcd.advertisedSubnets,
       oidc:[($m.cluster.apiServer.extraArgs // {} | keys[]) | select(startswith("oidc-"))],
       documents:([.[] | select(.kind!=null) |
         if (.kind | IN("HostnameConfig","LinkConfig","VLANConfig","DHCPv4Config","NetworkRuleConfig"))
         then . else {kind} end] | sort_by(.kind,.name))} |
      select(.install.disk and .install.image and .controlPlane and (.nodeIP.validSubnets|length)==1
        and (.documents|map(select(.kind=="NetworkRuleConfig"))|length)==3)'
}
verify_machine() {
  local expected actual config
  expected=$(projection <"$tmp/node.yaml") || return 1
  for config in v1alpha1 persistent; do
    actual=$(timeout 20 talosctl get machineconfig "$config" -o json |
      jq -er '.spec | select(type=="string")' | projection) || return 1
    [[ $actual == "$expected" ]] || return 1
  done
}
