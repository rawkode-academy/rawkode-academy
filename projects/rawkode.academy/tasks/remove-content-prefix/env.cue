package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

name:        "rawkode-academy-task-remove-content-prefix"
displayName: "Remove Content Prefix"

env: {
	R2_BUCKET_NAME: "rawkode-academy-content"

	environment: production: {
		R2_ACCOUNT_ID: schema.#OnePasswordRef & {
			ref: "op://Employee/w3etxulw37bsqb2rsna5px7y4u/api-tokens/account-id"
		}
		R2_ACCESS_KEY_ID: schema.#OnePasswordRef & {
			ref: "op://Employee/w3etxulw37bsqb2rsna5px7y4u/rawkode-academy-content/access-key-id"
		}
		R2_SECRET_ACCESS_KEY: schema.#OnePasswordRef & {
			ref: "op://Employee/w3etxulw37bsqb2rsna5px7y4u/rawkode-academy-content/secret-access-key"
		}
	}
}

ci: pipelines: {}

tasks: {
	run: schema.#Task & {
		hermetic: false
		command:  "bun"
		args: ["run", "start"]
	}
}
