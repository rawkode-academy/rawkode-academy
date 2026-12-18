package render

import (
	"encoding/yaml"
	cloud "github.com/rawkode-academy/rawkode-academy/projects/rawkode.cloud/model:cloud"
)

let p = cloud.production
slot: string             @tag(slot)
vlan: int & >=1 & <=4094 @tag(vlan,type=int)
let host = p.nodes[slot]
let link = "\(p.uplink).\(vlan)"
let lan = "\(host.ip)/32"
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
			apiServer: {
				certSANs: names
				extraArgs: {
					"oidc-issuer-url":      p.academy.issuer
					"oidc-client-id":       p.academy.client
					"oidc-username-claim":  "sub"
					"oidc-username-prefix": "academy:"
					"oidc-required-claim":  "sub=\(p.academy.subject)"
					"oidc-signing-algs":    "RS256"
				}
			}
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
		name:         "management"
		portSelector: {ports: [50000, 6443], protocol: "tcp"}
		ingress:      [{subnet: p.subnet}, {subnet: "100.64.0.0/10"}]
	},
	{
		apiVersion:   "v1alpha1"
		kind:         "NetworkRuleConfig"
		name:         "members"
		portSelector: {ports: [50001, 2379, 2380, 10250], protocol: "tcp"}
		ingress:      [{subnet: p.subnet}]
	},
])
