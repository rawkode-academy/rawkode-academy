package cuenv

import (
	"encoding/json"

	"github.com/cuenv/cuenv/schema"
	"registry.terraform.io/cloudflare/cloudflare:cloudflare_provider"
	"registry.terraform.io/infisical/infisical:infisical_provider"
	account_token "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_account_token"
	r2_bucket "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_r2_bucket"
	r2_bucket_cors "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_r2_bucket_cors"
	r2_bucket_lifecycle "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_r2_bucket_lifecycle"
	r2_managed_domain "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_r2_managed_domain"
	infisical_secret "registry.terraform.io/infisical/infisical/resources/infisical_secret"
	permission_groups "registry.terraform.io/cloudflare/cloudflare/data/cloudflare_account_api_token_permission_groups_list"
)

// Draft cuts for partner reviews (projects/collab.rawkode.academy): a private
// R2 bucket, separate from the
// public rawkode-academy-content. No r2.dev URL and no custom domain, so
// nothing in it is reachable without a signature. The portal signs short-lived
// URLs for one object at a time, with two API tokens scoped to this bucket
// alone: one that only reads (playback), one that writes (uploads). Their S3
// credentials are written to Infisical for the deploy. Released media never
// depends on this bucket: publishing copies the approved cut out of it.
//
// infrastructure/bootstrap creates the Infisical folder, lets the portal's
// deploy read it and this project's apply write it. Read the plan before merging: merging
// creates the bucket and the tokens.

_account: "0aeb879de8e3cdde5fb3d413025222ce"
_bucket:  "rawkode-academy-review-drafts"
_secretsFolder: "/projects/collab-rawkode-academy"

// How long a cut is kept after it is uploaded. Longer than any review stays
// open; an approved cut is copied out when it publishes.
_draftRetentionDays: 180

// Where each secret goes in Infisical.
_draftsSecret: {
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
		accessKeyId: _readOnly & {secretName: "CUENV_STATE_ACCESS_KEY_ID"}
		secretAccessKey: _readOnly & {secretName: "CUENV_STATE_SECRET_ACCESS_KEY"}
		context: apply: {
			accessKeyId: _readWrite & {secretName: "CUENV_STATE_ACCESS_KEY_ID"}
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
		drafts_bucket: r2_bucket.#Resource & {
			configuration: {
				account_id: _account
				name:       _bucket
			}
		}

		// No public r2.dev URL. A new bucket has none; this keeps it that way.
		drafts_no_public_url: r2_managed_domain.#Resource & {
			dependsOn: ["drafts_bucket"]
			configuration: {
				account_id:  _account
				bucket_name: _bucket
				enabled:     false
			}
		}

		drafts_lifecycle: r2_bucket_lifecycle.#Resource & {
			dependsOn: ["drafts_bucket"]
			configuration: {
				account_id:  _account
				bucket_name: _bucket
				rules: [{
					id:      "expire-review-cuts"
					enabled: true
					conditions: prefix: "reviews/"
					delete_objects_transition: condition: {
						type:    "Age"
						max_age: _draftRetentionDays * 24 * 60 * 60
					}
					abort_multipart_uploads_transition: condition: {
						type:    "Age"
						max_age: 24 * 60 * 60
					}
				}]
			}
		}

		// The browser uploads with a signed PUT from the portal. Playback with
		// <video src> needs no CORS.
		drafts_cors: r2_bucket_cors.#Resource & {
			dependsOn: ["drafts_bucket"]
			configuration: {
				account_id:  _account
				bucket_name: _bucket
				rules: [{
					id: "portal-uploads"
					allowed: {
						origins: ["https://collaborate.rawkode.academy"]
						methods: ["PUT", "GET", "HEAD"]
						headers: ["content-type"]
					}
					expose_headers: ["ETag"]
					max_age_seconds: 3600
				}]
			}
		}

		// Playback: reads objects in this bucket and nothing else.
		drafts_read_token: account_token.#Resource & {
			configuration: {
				account_id: _account
				name:       "collab-review-drafts-read"
				policies: [{
					effect:    "allow"
					resources: _bucketResources
					permission_groups: [{id: _permissions.workersR2StorageBucketItemRead}]
				}]
			}
		}

		// Uploads: reads and writes objects in this bucket and nothing else.
		drafts_write_token: account_token.#Resource & {
			configuration: {
				account_id: _account
				name:       "collab-review-drafts-write"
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
		drafts_read_access_key_id: infisical_secret.#Resource & {
			configuration: _draftsSecret & {
				name:  "DRAFTS_READ_ACCESS_KEY_ID"
				value: infrastructure.resources.drafts_read_token.outputs.id
			}
		}
		drafts_read_secret_access_key: infisical_secret.#Resource & {
			configuration: _draftsSecret & {
				name:  "DRAFTS_READ_SECRET_ACCESS_KEY"
				value: schema.#Sha256 & {of: infrastructure.resources.drafts_read_token.outputs.value}
			}
		}
		drafts_write_access_key_id: infisical_secret.#Resource & {
			configuration: _draftsSecret & {
				name:  "DRAFTS_WRITE_ACCESS_KEY_ID"
				value: infrastructure.resources.drafts_write_token.outputs.id
			}
		}
		drafts_write_secret_access_key: infisical_secret.#Resource & {
			configuration: _draftsSecret & {
				name:  "DRAFTS_WRITE_SECRET_ACCESS_KEY"
				value: schema.#Sha256 & {of: infrastructure.resources.drafts_write_token.outputs.value}
			}
		}
	}
}
