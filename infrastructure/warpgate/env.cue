package cuenv

import "github.com/cuenv/cuenv/schema"

// Run by hand with 1Password credentials, like projects/rawkode.cloud. Kept apart from it so that
// an apply here can never change a server.
_ownEnvironment:     true
_ownCloudflareToken: true

let _infrastructure = [{allowInfrastructure: ["plan", "apply", "import", "destroy"]}]

schema.#Project & {
	name:        "infrastructure-warpgate"
	displayName: "Warpgate"

	env: {
		CLOUDFLARE_API_TOKEN: {
			value:    schema.#OnePasswordRef & {ref: "op://Employee/Cloudflare/api-tokens/all-access"}
			policies: _infrastructure
		}
		INFISICAL_UNIVERSAL_AUTH_CLIENT_ID: {
			value:    schema.#OnePasswordRef & {ref: "op://Employee/Infisical/machine-identity/client-id"}
			policies: _infrastructure
		}
		INFISICAL_UNIVERSAL_AUTH_CLIENT_SECRET: {
			value:    schema.#OnePasswordRef & {ref: "op://Employee/Infisical/machine-identity/client-secret"}
			policies: _infrastructure
		}
	}
}
