package domains

import "github.com/rawkode-academy/rawkode-academy/infrastructure/dns/zone"

zones: "rawkode.chat": zone.#CloudflareRegistrar & zone.#NoEmail & {
	id: "e42b49b075a643a2fb4ebfba59abf4b2"
	txt: "@": spf: ttl: 300

	// Waddle S2S discovery for the rawkode.chat tenant (RFC 6120 SRV, served by
	// the Waddle server on 5269).
	srv: {
		"_xmpp-server._tcp":        {weight: 5, port: 5269, target: "xmpp.waddle.social"}
		"_xmpp-server._tcp.muc":    {weight: 5, port: 5269, target: "xmpp.waddle.social"}
		"_xmpp-server._tcp.spaces": {weight: 5, port: 5269, target: "xmpp.waddle.social"}
	}
	// Waddle XMPP; DNS only, XMPP cannot go through the Cloudflare proxy.
	cname: {
		waddle:                  target: "xmpp.waddle.social"
		"_acme-challenge":        target: "rawkode.chat.acme.waddle.social"
		"_acme-challenge.muc":    target: "muc.rawkode.chat.acme.waddle.social"
		"_acme-challenge.spaces": target: "spaces.rawkode.chat.acme.waddle.social"
	}
}
