package cuenv

import (
	"encoding/json"

	"github.com/cuenv/cuenv/schema"
	account_token "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_account_token"
	r2_bucket "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_r2_bucket"
	infisical_secret "registry.terraform.io/infisical/infisical/resources/infisical_secret"
)

// A bucket and token for the rehearsal that ran at code.rawkode.dev before the
// live forge moved there, so it couldn't touch the live forge's data. Removing
// this file destroys both on the next apply, so do that in a change of its own.
_rehearsalBucket: "rawkode-academy-tartan-rehearsal"

infrastructure: resources: {
	rehearsal_bucket: r2_bucket.#Resource & {
		configuration: {
			account_id: _account
			name:       _rehearsalBucket
		}
	}
	rehearsal_token: account_token.#Resource & {
		configuration: {
			account_id: _account
			name:       "tartan-rehearsal"
			policies: [{
				effect:    "allow"
				resources: json.Marshal({"com.cloudflare.edge.r2.bucket.\(_account)_default_\(_rehearsalBucket)": "*"})
				permission_groups: [
					{id: _permissions.workersR2StorageBucketItemWrite},
					{id: _permissions.workersR2StorageBucketItemRead},
				]
			}]
		}
	}
	rehearsal_access_key: infisical_secret.#Resource & {
		configuration: _tartanSecret & {
			name:  "TARTAN_REHEARSAL_S3_ACCESS_KEY"
			value: infrastructure.resources.rehearsal_token.outputs.id
		}
	}
	rehearsal_secret_key: infisical_secret.#Resource & {
		configuration: _tartanSecret & {
			name:             "TARTAN_REHEARSAL_S3_SECRET_KEY"
			value_wo:         schema.#Sha256 & {of: infrastructure.resources.rehearsal_token.outputs.value}
			value_wo_version: 1
		}
	}
}
