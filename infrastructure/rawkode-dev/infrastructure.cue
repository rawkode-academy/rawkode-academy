package cuenv

import (
	"registry.terraform.io/cloudflare/cloudflare:cloudflare_provider"
	"registry.terraform.io/hashicorp/random:random_provider"
	secrets_store_secret "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_secrets_store_secret"
	random_id "registry.terraform.io/hashicorp/random/resources/random_id"
)

// REPO_KEM_KEY lives in the account's Cloudflare Secrets Store and reaches the
// rawkode-dev Worker through `secrets_store_secrets` in
// projects/rawkode.dev/wrangler.jsonc, which must name the same store and
// secret.
_account:              "0aeb879de8e3cdde5fb3d413025222ce"
_secretsStoreId:       "492e5e40b9d64ebeac7e7a77db91ff6e" // default_secrets_store
_repoKemKeySecretName: "rawkode-dev-repo-kem-key"

infrastructure: {
	// The cuenv-state R2 bucket, which holds all cuenv state keyed by module
	// path. The state is the only readable copy of the key (the Secrets Store
	// never returns it), so keep the bucket private and its history on.
	state: s3: {
		bucket:   "cuenv-state"
		region:   "auto"
		endpoint: "https://\(_account).r2.cloudflarestorage.com"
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
		random:     random_provider.#Provider
	}

	// Plan (and comment the plan) on pull requests with the read-only
	// credentials; apply on pushes to main.
	workflows: {
		plan: environment:  "infrastructure-plan"
		apply: environment: "infrastructure"
	}

	resources: {
		// The P-256 private scalar behind did:web:rawkode.dev#atproto_kem, which
		// Alteran reads as 64 hex characters. 32 random bytes are a valid
		// scalar unless they are zero or at least the curve order, which
		// happens with probability below 2^-32. It has no keepers, so it never
		// changes: replacing it rotates #atproto_kem and invalidates in-flight
		// ATProto Spaces credentials.
		repo_kem_key_bytes: random_id.#Resource & {
			configuration: byte_length: 32
		}

		repo_kem_key: secrets_store_secret.#Resource & {
			configuration: {
				account_id: _account
				store_id:   _secretsStoreId
				name:       _repoKemKeySecretName
				scopes: ["workers"]
				comment: "rawkode.dev Alteran PDS: P-256 key behind did:web:rawkode.dev#atproto_kem"
				value:   infrastructure.resources.repo_kem_key_bytes.outputs.hex
			}
		}
	}
}
