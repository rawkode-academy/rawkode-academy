package cuenv

import (
	"registry.terraform.io/cloudflare/cloudflare:cloudflare_provider"
	d1_database "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_d1_database"
)

// The D1 databases of platform services that are provisioned as code. A
// service's service.cue still names its database by id (wrangler needs it), so
// copy the id Cloudflare assigns into databaseId after the first apply; the
// plan shows it as a computed value.
//
// Older services' databases were created by hand. New ones belong here.

_account: "0aeb879de8e3cdde5fb3d413025222ce"

infrastructure: {
	state: s3: {
		bucket:   "cuenv-state"
		region:   "auto"
		endpoint: "https://0aeb879de8e3cdde5fb3d413025222ce.r2.cloudflarestorage.com"
		// Used by plans and state commands: this key can't write.
		accessKeyId: _readOnly & {secretName: "CUENV_STATE_ACCESS_KEY_ID"}
		secretAccessKey: _readOnly & {secretName: "CUENV_STATE_SECRET_ACCESS_KEY"}
		context: apply: {
			accessKeyId: _readWrite & {secretName: "CUENV_STATE_ACCESS_KEY_ID"}
			secretAccessKey: _readWrite & {secretName: "CUENV_STATE_SECRET_ACCESS_KEY"}
		}
	}

	providers: {
		cloudflare: cloudflare_provider.#Provider
	}

	// Plan (and comment the plan) on pull requests; apply on pushes to main.
	workflows: {
		plan: environment:  "infrastructure-plan"
		apply: environment: "infrastructure"
	}

	resources: {
		// Show seasons: platform/show-seasons.
		show_seasons_db: d1_database.#Resource & {
			configuration: {
				account_id: _account
				name:       "platform-show-seasons"
			}
		}
	}
}
