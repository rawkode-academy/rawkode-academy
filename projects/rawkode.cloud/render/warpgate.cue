package render

import (
	"encoding/yaml"
	cloud "github.com/rawkode-academy/rawkode-academy/projects/rawkode.cloud/model:cloud"
)

let wg = cloud.production.warpgate
let oidc = cloud.production.academy
let serverTLS = {certificate: "tls.crt", key: "tls.key"}

// Host configuration fragment. The daemon requires provider.client_secret.
// Only the host's secret manager may complete this field at runtime.
warpgate: {
	external_host: wg.host
	http: serverTLS & {
		listen:        "127.0.0.1:443"
		external_port: 443
	}
	kubernetes: serverTLS & {
		enable:        true
		listen:        "127.0.0.1:\(wg.port)"
		external_port: wg.port
		// Limit reuse of a prior authorization for correlated kubectl requests.
		session_max_age: "5m"
	}
	sso_providers: [{
		name:              "academy"
		label:             "Rawkode Academy"
		match_by:          "subject"
		auto_create_users: false
		return_url_domain: "external_host"
		return_url_prefix: "@"
		provider: {
			type:                         "custom"
			issuer_url:                   oidc.issuer
			client_id:                    oidc.webClient
			scopes:                       ["profile", "email"]
			additional_trusted_audiences: [oidc.client]
			trust_unknown_audiences:      false
			// An absent mapping can pass role claims straight through.
			role_mappings:       {}
			admin_role_mappings: {}
		}
		kubernetes: {client_id: oidc.client, scopes: ["openid"]}
	}]
}

// Warpgate resources are reconciled on the external host, outside Flux.
resources: yaml.MarshalStream([
	{
		apiVersion: "warpgate/v1"
		kind:       "Role"
		metadata: name:   wg.role
		spec: is_default: false
	},
	{
		apiVersion: "warpgate/v1"
		kind:       "Target"
		metadata: name: wg.target
		spec: {
			roles:                    [wg.role]
			ticket_requests_disabled: true
			options: kubernetes: {
				cluster_url:   cloud.production.api
				tls:           {mode: "required", verify: true}
				impersonation: "off"
				auth:          {kind: "token", token: "secret://vault/kv/rawkode-cloud#observer"}
			}
		}
	},
])
