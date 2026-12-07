package domains

import "github.com/rawkode-academy/rawkode-academy/infrastructure/dns/zone"

zones: "rawkode.cloud": zone.#CloudflareRegistrar & zone.#NoEmail & {
	id: "74966f6182319530ff6e643516300350"
	txt: "@": spf: ttl: 300

	// Teleport (projects/rawkode.cloud/gitops/teleport), served through the
	// cluster Gateway's TLS passthrough listeners. Unproxied: Teleport speaks
	// its own TLS and SSH on 443. The wildcard is the Kubernetes proxy name.
	a: {
		teleport:     "62.210.216.57": ttl: 60
		"*.teleport": "62.210.216.57": ttl: 60
	}
}
