package cuenv

import "github.com/cuenv/cuenv/schema"

_ownEnvironment: true

// Run by hand with 1Password credentials, like infrastructure/bootstrap.
_ownCloudflareToken: true

let _infraActions = [
	"plan",
	"apply",
	"import",
	"destroy",
	"state-list",
	"state-remove",
	"state-recover",
	"state-pull",
	"state-restore",
	"state-migrate",
	"state-rename",
	"unlock",
]

schema.#Project & {
	name:        "rawkode-cloud"
	displayName: "Rawkode Cloud"
	group:       "Sites"

	env: {
		CLOUDFLARE_API_TOKEN: {
			value:    schema.#OnePasswordRef & {ref: "op://Employee/Cloudflare/api-tokens/all-access"}
			policies: [{allowInfrastructure: _infraActions}]
		}
		// A NetBird personal access token, for the network and setup key.
		NB_PAT: {
			value:    schema.#OnePasswordRef & {ref: "op://Employee/netbird-access-token/password"}
			policies: [{allowInfrastructure: _infraActions}]
		}
		INFISICAL_UNIVERSAL_AUTH_CLIENT_ID: {
			value:    schema.#OnePasswordRef & {ref: "op://Employee/Infisical/machine-identity/client-id"}
			policies: [{allowInfrastructure: _infraActions}]
		}
		INFISICAL_UNIVERSAL_AUTH_CLIENT_SECRET: {
			value:    schema.#OnePasswordRef & {ref: "op://Employee/Infisical/machine-identity/client-secret"}
			policies: [{allowInfrastructure: _infraActions}]
		}
	}

	tasks: {
		cilium: schema.#Task & {
			description: "Render the Cilium manifest that Talos applies at bootstrap"
			hermetic:    false
			command:     "bash"
			args:        ["scripts/cilium.sh"]
			inputs:      ["scripts/cilium.sh", "manifests/cilium-values.yaml"]
		}
	}
}
