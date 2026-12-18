package render

import (
	"encoding/yaml"
	"list"
	cloud "github.com/rawkode-academy/rawkode-academy/projects/rawkode.cloud/model:cloud"
)

let p = cloud.production
slot: string             @tag(slot)
vlan: int & >=1 & <=4094 @tag(vlan,type=int)
let host = p.nodes[slot]
let link = "\(p.uplink).\(vlan)"
let lan = "\(host.ip)/32"
let members = [for _, node in p.nodes {subnet: "\(node.ip)/32"}]
let names = [host.dns, host.name, host.ip]

// Image Factory receives no secrets. Only bring up DHCP on the VLAN before
// the node has its firewall policy and mutual TLS.
schematic: p.schematic & {
	customization: extraKernelArgs: [
		"ip=:::::\(p.uplink):off", "vlan=\(link):\(p.uplink)", "ip=\(link):dhcp",
	]
}

patch: yaml.MarshalStream([
	{
		machine: {
			certSANs: names
			install: disk: p.disk
			kubelet: nodeIP: validSubnets: [lan]
		}
		cluster: {
			allowSchedulingOnControlPlanes: true
			network: cni: name: "none"
			proxy: disabled:         true
			etcd: advertisedSubnets: [lan]
			// Academy authenticates at Warpgate only.
			apiServer: certSANs: names
		}
	},
	{apiVersion: "v1alpha1", kind: "HostnameConfig", hostname: host.name},
	{apiVersion: "v1alpha1", kind: "LinkConfig", name: p.uplink, up: true},
	{apiVersion: "v1alpha1", kind: "VLANConfig", name: link, parent: p.uplink, vlanID: vlan},
	{apiVersion: "v1alpha1", kind: "DHCPv4Config", name: p.uplink, ignoreHostname: true},
	{apiVersion: "v1alpha1", kind: "DHCPv4Config", name: link, ignoreHostname: true, routeMetric: 2048},
	{
		apiVersion:   "v1alpha1"
		kind:         "NetworkRuleConfig"
		name:         "kubernetes"
		portSelector: {ports: [6443], protocol: "tcp"}
		// The control planes and isolated bootstrap/admin host also use 6443.
		ingress: list.Concat([members, [
			{subnet: "\(#ApprovedSources.gateway)/32"},
			{subnet: "\(#ApprovedSources.recovery)/32"},
		]])
	},
	{
		apiVersion:   "v1alpha1"
		kind:         "NetworkRuleConfig"
		name:         "talos-recovery"
		portSelector: {ports: [50000], protocol: "tcp"}
		ingress:      [{subnet: "\(#ApprovedSources.recovery)/32"}]
	},
	{
		apiVersion:   "v1alpha1"
		kind:         "NetworkRuleConfig"
		name:         "members"
		portSelector: {ports: [50001, 2379, 2380, 10250], protocol: "tcp"}
		ingress:      members
	},
])
