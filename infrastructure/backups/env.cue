package cuenv

import "github.com/cuenv/cuenv/schema"

// Run by hand with 1Password credentials, like projects/rawkode.cloud. Kept apart from it so that
// an apply here can never change a server, and the key to the backups stays out of CI.
_ownEnvironment:     true
_ownCloudflareToken: true

let _infrastructure = [{allowInfrastructure: ["plan", "apply", "import", "destroy"]}]

schema.#Project & {
	name:        "infrastructure-backups"
	displayName: "Rawkode Cloud backups"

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
		// An API key of Scaleway that may make projects, buckets and keys.
		SCW_ACCESS_KEY: {
			value:    schema.#OnePasswordRef & {ref: "op://rawkode.cloud/scaleway/username"}
			policies: _infrastructure
		}
		SCW_SECRET_KEY: {
			value:    schema.#OnePasswordRef & {ref: "op://rawkode.cloud/scaleway/password"}
			policies: _infrastructure
		}
		SCW_DEFAULT_ORGANIZATION_ID: {
			value:    schema.#OnePasswordRef & {ref: "op://rawkode.cloud/scaleway/organization-id"}
			policies: _infrastructure
		}
	}
}
