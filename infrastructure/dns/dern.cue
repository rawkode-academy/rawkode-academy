package cuenv

import (
	"encoding/json"
	"list"

	"github.com/rawkode-academy/rawkode-academy/infrastructure/dns/domains"
	domain "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_workers_custom_domain"
	worker "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_workers_script"
)

// This list grants access to Dern recovery credentials. Only add reviewed
// production app signing certificates. Never use an Actions debug key or
// the Play upload key. With no verified certificate the response is [].
_dernLinks: #DernLinks & {
	// Google Play app signing certificate for academy.rawkode.dern.
	fingerprints: ["23:E4:4E:4E:FB:88:09:CE:33:41:0D:14:6B:C3:27:82:7A:DE:69:FC:CA:A4:D0:9D:18:18:D4:25:CA:17:38:E0"]
}

#DernLinks: {
	fingerprints: [...string & =~"^([0-9A-F]{2}:){31}[0-9A-F]{2}$"] & list.UniqueItems()
	statements: [for fingerprint in fingerprints {
		// Publish both relations documented for Android Credential Manager.
		// https://developer.android.com/identity/credential-manager/prerequisites
		relation: [
			"delegate_permission/common.handle_all_urls",
			"delegate_permission/common.get_login_creds",
		]
		target: {
			namespace:                "android_app"
			package_name:             "academy.rawkode.dern"
			sha256_cert_fingerprints: [fingerprint]
		}
	}]
	source: """
		export default {
		  fetch(request) {
		    const url = new URL(request.url);
		    if (url.origin !== "https://dern.rawkode.academy" || url.pathname !== "/.well-known/assetlinks.json") {
		      return new Response(null, {status: 404});
		    }
		    if (!["GET", "HEAD"].includes(request.method)) {
		      return new Response(null, {status: 405, headers: {Allow: "GET, HEAD"}});
		    }
		    return new Response(request.method === "HEAD" ? null : '\(json.Marshal(statements))', {
		      headers: {
		        "Content-Type": "application/json",
		        "Cache-Control": "public, max-age=300",
		        "X-Content-Type-Options": "nosniff",
		        "Strict-Transport-Security": "max-age=31536000"
		      }
		    });
		  }
		};
		"""
}

_dernAccount: "0aeb879de8e3cdde5fb3d413025222ce"

infrastructure: resources: {
	dern_assetlinks: worker.#Resource & {
		configuration: {
			account_id:         _dernAccount
			script_name:        "dern-assetlinks"
			compatibility_date: "2026-01-01"
			main_module:        "index.js"
			content:            _dernLinks.source
		}
	}

	// The custom domain provisions the DNS record and edge certificate.
	// Reference the deployed script so cuenv orders creation and teardown.
	dern_passkey_domain: domain.#Resource & {
		configuration: {
			account_id: _dernAccount
			zone_id:    domains.zones["rawkode.academy"].id
			hostname:   "dern.rawkode.academy"
			service:    infrastructure.resources.dern_assetlinks.outputs.script_name
		}
	}
}
