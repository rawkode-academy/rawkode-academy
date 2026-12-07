package cuenv

import (
	"encoding/json"

	"github.com/cuenv/cuenv/schema"
	"registry.terraform.io/cloudflare/cloudflare:cloudflare_provider"
	"registry.terraform.io/infisical/infisical:infisical_provider"
	"registry.terraform.io/hashicorp/tls:tls_provider"
	"registry.terraform.io/iwarapter/jwks:jwks_provider"
	private_key "registry.terraform.io/hashicorp/tls/resources/tls_private_key"
	jwks_from_key "registry.terraform.io/iwarapter/jwks/data/jwks_from_key"
	account_token "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_account_token"
	r2_bucket "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_r2_bucket"
	r2_managed_domain "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_r2_managed_domain"
	infisical_secret "registry.terraform.io/infisical/infisical/resources/infisical_secret"
	permission_groups "registry.terraform.io/cloudflare/cloudflare/data/cloudflare_account_api_token_permission_groups_list"
)

// Tartan's secrets (projects/tartan), written to Infisical, where the
// cluster's ExternalSecret reads them (projects/tartan/gitops/external-secret.yaml):
//
// - a private R2 bucket holding Git objects (git/), the forge's CUE registry
//   and extension packages (tartan/). No r2.dev URL and no custom domain: only
//   the forge reaches it, with one API token scoped to this bucket alone.
// - the forge's ES256 key for linking ATProto accounts, as the private JWKS
//   TARTAN_OAUTH_KEYS_FILE holds.
//
// infrastructure/bootstrap creates the Infisical folder and lets this
// project's apply write it. Merging creates the bucket and the token.

_account:       "0aeb879de8e3cdde5fb3d413025222ce"
_bucket:        "rawkode-academy-tartan"
_secretsFolder: "/projects/tartan"

_tartanSecret: {
	workspace_id: _infisicalSecret.projectId
	env_slug:     _infisicalSecret.environment
	folder_path:  _secretsFolder
}

_bucketResources: json.Marshal({
	"com.cloudflare.edge.r2.bucket.\(_account)_default_\(_bucket)": "*"
})

_permissionNames: {
	workersR2StorageBucketItemWrite: "Workers R2 Storage Bucket Item Write"
	workersR2StorageBucketItemRead:  "Workers R2 Storage Bucket Item Read"
}

_permissions: {
	for k, _ in _permissionNames {
		(k): schema.#Select & {
			from: infrastructure.data[k].outputs.result
			path: [0, "id"]
			type: "string"
		}
	}
}

infrastructure: {
	state: s3: {
		bucket:   "cuenv-state"
		region:   "auto"
		endpoint: "https://0aeb879de8e3cdde5fb3d413025222ce.r2.cloudflarestorage.com"
		// Used by plans and state commands: this key can't write.
		accessKeyId:     _readOnly & {secretName: "CUENV_STATE_ACCESS_KEY_ID"}
		secretAccessKey: _readOnly & {secretName: "CUENV_STATE_SECRET_ACCESS_KEY"}
		context: apply: {
			accessKeyId:     _readWrite & {secretName: "CUENV_STATE_ACCESS_KEY_ID"}
			secretAccessKey: _readWrite & {secretName: "CUENV_STATE_SECRET_ACCESS_KEY"}
		}
	}

	providers: {
		cloudflare: cloudflare_provider.#Provider
		tls:        tls_provider.#Provider
		jwks:       jwks_provider.#Provider
		infisical: infisical_provider.#Provider & {
			configuration: {
				host: "https://app.infisical.com"
				auth: oidc: {}
			}
		}
	}

	// Plan (and comment the plan) on pull requests; apply on pushes to main.
	workflows: {
		plan: environment:  "infrastructure-plan"
		apply: environment: "infrastructure"
	}

	data: {
		// The key as a private JWK (it keeps `d`).
		oauth_jwk: jwks_from_key.#DataSource & {
			configuration: {
				key: infrastructure.resources.oauth_key.outputs.private_key_pem
				kid: infrastructure.resources.oauth_key.outputs.id
				alg: "ES256"
				use: "sig"
			}
		}
		for k, n in _permissionNames {
			(k): permission_groups.#DataSource & {
				configuration: {
					account_id: _account
					name:       n
				}
				outputs: result: type: "list"
			}
		}
	}

	resources: {
		bucket: r2_bucket.#Resource & {
			configuration: {
				account_id: _account
				name:       _bucket
			}
		}

		// No public r2.dev URL. A new bucket has none; this keeps it that way.
		no_public_url: r2_managed_domain.#Resource & {
			dependsOn: ["bucket"]
			configuration: {
				account_id:  _account
				bucket_name: _bucket
				enabled:     false
			}
		}

		// The forge and walgit: read and write objects in this bucket and nothing else.
		token: account_token.#Resource & {
			configuration: {
				account_id: _account
				name:       "tartan"
				policies: [{
					effect:    "allow"
					resources: _bucketResources
					permission_groups: [
						{id: _permissions.workersR2StorageBucketItemWrite},
						{id: _permissions.workersR2StorageBucketItemRead},
					]
				}]
			}
		}

		// R2's S3 credentials derive from an API token: the access key is its
		// ID, and the secret key is the SHA-256 of its value.
		access_key: infisical_secret.#Resource & {
			configuration: _tartanSecret & {
				name:  "TARTAN_S3_ACCESS_KEY"
				value: infrastructure.resources.token.outputs.id
			}
		}
		secret_key: infisical_secret.#Resource & {
			configuration: _tartanSecret & {
				name:  "TARTAN_S3_SECRET_KEY"
				value: schema.#Sha256 & {of: infrastructure.resources.token.outputs.value}
			}
		}

		// ATProto authorization servers verify the forge's client assertions
		// with this key. Replacing it ends every signing session made
		// through the forge.
		oauth_key: private_key.#Resource & {
			configuration: {
				algorithm:   "ECDSA"
				ecdsa_curve: "P256"
			}
		}
		oauth_keys: infisical_secret.#Resource & {
			configuration: _tartanSecret & {
				name:  "TARTAN_OAUTH_KEYS"
				value: schema.#Format & {parts: ["{\"keys\":[", infrastructure.data.oauth_jwk.outputs.jwks, "]}"]}
			}
		}
	}
}
