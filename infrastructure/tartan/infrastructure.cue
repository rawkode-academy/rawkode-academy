package cuenv

import (
	"encoding/json"

	"github.com/cuenv/cuenv/schema"
	"registry.terraform.io/cloudflare/cloudflare:cloudflare_provider"
	"registry.terraform.io/infisical/infisical:infisical_provider"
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
//   TARTAN_OAUTH_KEYS_FILE holds, made by oauth-keygen.ts and written
//   write-only, so it never reaches state. The R2 secret key is written
//   write-only too, from the token's output: only the token's own record
//   holds its value, as the provider returns it.
// - the ES256 key native CI signs in to Namespace with, as its own JWKS, and
//   the password between the forge and its Rivet engine.
// - the gateway's independent key for sealing MCP webhook destinations and
//   signing secrets. All three are random and write-only.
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
				name: "TARTAN_S3_SECRET_KEY"
				// Resolved at apply and never stored here. Bump value_wo_version
				// after replacing the token so the new key reaches Infisical.
				value_wo:         schema.#Sha256 & {of: infrastructure.resources.token.outputs.value}
				value_wo_version: 1
			}
		}

		// ATProto authorization servers verify the forge's client assertions
		// with this key. It is generated when the secret is created and goes
		// straight to Infisical as a write-only value, never into state. Bump
		// value_wo_version to rotate it, which ends every signing session
		// made through the forge.
		oauth_keys: infisical_secret.#Resource & {
			configuration: _tartanSecret & {
				name: "TARTAN_OAUTH_KEYS"
				// cuenv runs the resolver from where it was started, outside the
				// dev shell, so enter both.
				value_wo: schema.#WriteOnly & schema.#ExecSecret & {
					command: "sh"
					args:    ["-c", "cd \"$(git rev-parse --show-toplevel)/infrastructure/tartan\" && cuenv exec -- bun oauth-keygen.ts"]
				}
				value_wo_version: 1
			}
		}

		// Native CI's own key (forge.cue ci...provider "self_issuer"). The forge
		// publishes its public half, so rotating it needs no change at Namespace.
		ci_oidc_key: infisical_secret.#Resource & {
			configuration: _tartanSecret & {
				name: "TARTAN_CI_OIDC_KEY"
				value_wo: schema.#WriteOnly & schema.#ExecSecret & {
					command: "sh"
					args:    ["-c", "cd \"$(git rev-parse --show-toplevel)/infrastructure/tartan\" && cuenv exec -- bun oauth-keygen.ts"]
				}
				value_wo_version: 1
			}
		}

		// Keep this stable across gateway restarts. Losing it prevents delivery
		// for existing subscriptions until their owners subscribe again.
		mcp_events_key: infisical_secret.#Resource & {
			configuration: _tartanSecret & {
				name: "TARTAN_MCP_EVENTS_KEY"
				value_wo: schema.#WriteOnly & schema.#ExecSecret & {
					command: "sh"
					args:    ["-c", "head -c 32 /dev/urandom | base64 | tr -d '\\n'"]
				}
				value_wo_version: 1
			}
		}

		// The engine's admin token. Restart the engine and the forge after
		// rotating it.
		engine_token: infisical_secret.#Resource & {
			configuration: _tartanSecret & {
				name: "TARTAN_ENGINE_TOKEN"
				value_wo: schema.#WriteOnly & schema.#ExecSecret & {
					command: "sh"
					args:    ["-c", "od -An -N32 -tx1 /dev/urandom | tr -d ' \\n'"]
				}
				value_wo_version: 1
			}
		}
	}
}
