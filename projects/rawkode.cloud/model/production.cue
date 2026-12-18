package cloud

// The inventory describes the intended cluster. A slot becomes billable only
// after it is explicitly listed in infrastructure/rawkode-cloud/orders.cue.
production: {
	name:    "production"
	project: "6f6da5bd-f7a3-45ac-b0f1-3aae5bd0f436"
	zone:    "fr-par-1"
	region:  "fr-par"
	network: "\(name)-private"
	subnet:  "10.77.0.0/24"
	offer:   "EM-A610R-NVMe"
	billing: "monthly"
	uplink:  "eno1"
	disk:    "/dev/nvme0n1"
	api:     "https://\(nodes.cp01.ip):6443"
	gitops:  "oci://ghcr.io/rawkode-academy/rawkode-academy/cloud-platform"
	versions: {
		talos:      "v1.13.14"
		kubernetes: "1.36.8"
		cilium:     "1.20.6"
		flux:       "v2.10.2"
		gatewayAPI: "v1.4.1"
	}
	academy: {
		issuer:      "https://id.rawkode.academy"
		client:      "rawkode-cloud-kubectl"
		redirect:    "http://127.0.0.1:18000/"
		webClient:   "rawkode-cloud-warpgate"
		webRedirect: "https://\(warpgate.host)/@warpgate/api/sso/return"
	}
	warpgate: {
		version: "v0.32.0"
		host:    "access.rawkode.cloud"
		port:    8443
		target:  "rawkode-cloud-production"
		role:    "rawkode-cloud-observer"
	}
	schematic: customization: {
		bootloader: "sd-boot"
		systemExtensions: officialExtensions: [
			"siderolabs/amd-ucode", "siderolabs/btrfs",
			"siderolabs/nvme-cli",
		]
	}
	let prefix = name
	nodes: {
		for slot, octet in {"01": 11, "02": 12, "03": 13} {
			"cp\(slot)": {
				name: "\(prefix)-control-plane-\(slot)"
				ip:   "10.77.0.\(octet)"
				dns:  "\(name).rka.internal"
			}
		}
	}
}

#ID: string & =~"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"

// A private network option can be included in the offer.
#Order: {
	networkID: #ID
	ipamID:    #ID
	offerID:   #ID
	options:   [] | [{id: #ID}]
}
