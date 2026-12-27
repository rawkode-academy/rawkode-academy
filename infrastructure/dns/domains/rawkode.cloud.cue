package domains

import "github.com/rawkode-academy/rawkode-academy/infrastructure/dns/zone"

zones: "rawkode.cloud": zone.#CloudflareRegistrar & zone.#NoEmail & {
	id: "74966f6182319530ff6e643516300350"
	txt: "@": spf: ttl: 300

	// Warpgate and the apps behind it, on both nodes. Not proxied: the cluster has its own
	// certificates.
	a: {
		for name in ["@", "hubble", "openclaw"] {
			(name): {
				"62.210.216.250": {}
				"62.210.216.237": {}
			}
		}
	}
}
