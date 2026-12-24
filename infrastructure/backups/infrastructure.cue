@extern(embed)

package cuenv

import (
	"encoding/json"
	"strings"

	"github.com/cuenv/cuenv/schema"
	"registry.terraform.io/cloudflare/cloudflare:cloudflare_provider"
	"registry.terraform.io/hashicorp/random:random_provider"
	"registry.terraform.io/infisical/infisical:infisical_provider"
	"registry.terraform.io/scaleway/scaleway:scaleway_provider"
	account_token "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_account_token"
	permission_groups "registry.terraform.io/cloudflare/cloudflare/data/cloudflare_account_api_token_permission_groups_list"
	r2_bucket "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_r2_bucket"
	r2_managed_domain "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_r2_managed_domain"
	random_password "registry.terraform.io/hashicorp/random/resources/random_password"
	infisical_identity_kubernetes_auth "registry.terraform.io/infisical/infisical/resources/infisical_identity_kubernetes_auth"
	infisical_project_role "registry.terraform.io/infisical/infisical/resources/infisical_project_role"
	infisical_project_scoped_identity "registry.terraform.io/infisical/infisical/resources/infisical_project_scoped_identity"
	infisical_secret "registry.terraform.io/infisical/infisical/resources/infisical_secret"
	infisical_secret_folder "registry.terraform.io/infisical/infisical/resources/infisical_secret_folder"
	account_project "registry.terraform.io/scaleway/scaleway/resources/scaleway_account_project"
	iam_api_key "registry.terraform.io/scaleway/scaleway/resources/scaleway_iam_api_key"
	iam_application "registry.terraform.io/scaleway/scaleway/resources/scaleway_iam_application"
	iam_policy "registry.terraform.io/scaleway/scaleway/resources/scaleway_iam_policy"
	object_bucket "registry.terraform.io/scaleway/scaleway/resources/scaleway_object_bucket"
	baremetal_server "registry.terraform.io/scaleway/scaleway/data/scaleway_baremetal_server"
	api_key "registry.terraform.io/scaleway/scaleway/data/scaleway_iam_api_key"
	object_bucket_policy "registry.terraform.io/scaleway/scaleway/resources/scaleway_object_bucket_policy"
	object_bucket_lock "registry.terraform.io/scaleway/scaleway/resources/scaleway_object_bucket_lock_configuration"
)

// What the backups of rawkode.cloud need from outside the cluster
// (projects/rawkode.cloud/gitops/config/backups):
//
// - the store, a private bucket at Scaleway in Amsterdam. The originals are in R2, so losing one
//   provider never loses both. For 30 days nobody can delete or change what was written to it.
// - a small R2 bucket for the notes: when each backup last worked. It holds nothing else.
// - keys that only read Tartan's and Warpgate's buckets.
// - a folder in Infisical with all of these and the store's passphrase, and an identity for the
//   cluster that can read that folder and nothing else. Its ID goes in
//   projects/rawkode.cloud/gitops/config/secrets.yaml.
// - a second folder with a key that only reads the notes, for the alarm.

_account: "0aeb879de8e3cdde5fb3d413025222ce"
_region:  "nl-ams"
_store:   "rawkode-cloud-backups"
_notes:   "rawkode-cloud-backup-notes"

// How long nobody can delete a backup. It can be made longer, never shorter for what is there.
_lockedDays: 30

_infisical: {
	projectId:   "6575a392d7a5ef0555ade86b"
	environment: "production"
	parent:      "/projects/rawkode-cloud"
}

// Any server of Rawkode Cloud: it tells which Scaleway organization this belongs to.
_server: "c8f6cc6d-05c6-451a-9c2e-e16a54693944"

_kubernetesHost: "https://kubernetes.rawkode.cloud:6443"
// The same certificate as in projects/rawkode.cloud/kubeconfig.yaml, which CUE can't read from here.
_kubernetesCA: string @embed(file=kubernetes-ca.crt, type=text)

// Both folders are apart from the one above them, which holds the cluster's admin credentials.
_secret: {
	for folder in ["backups", "backup-alarm"] {
		(folder): {
			workspace_id: _infisical.projectId
			env_slug:     _infisical.environment
			folder_path:  "\(_infisical.parent)/\(folder)"
		}
	}
}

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

// Keys for R2. Each is for one bucket, may do one thing, and goes to one folder.
_r2Keys: [string]: {
	bucket: string
	may:    *"workersR2StorageBucketItemRead" | "workersR2StorageBucketItemWrite"
	folder: *"backups" | "backup-alarm"
	secret: string
}
_r2Keys: {
	tartan:       {bucket: "rawkode-academy-tartan", secret: "TARTAN"}
	warpgate:     {bucket: "rawkode-cloud-warpgate", secret: "WARPGATE"}
	notes_writer: {bucket: _notes, secret: "NOTES", may: "workersR2StorageBucketItemWrite"}
	notes_reader: {bucket: _notes, secret: "NOTES", folder: "backup-alarm"}
}

// Who may do what in the store. Scaleway refuses everybody and everything else, apart from the
// organization's owner, who can always change these rules.
_storeRules: json.Marshal({
	Version: "2023-04-17"
	Id:      "backups"
	Statement: [{
		// The jobs may delete, which Plakar's locks and tidying need, but not old versions: without
		// s3:DeleteObjectVersion a delete only hides an object, for longer than the lock lasts. New
		// backups reuse pieces that are older than the lock, so the lock alone wouldn't protect them.
		Sid:    "jobs"
		Effect: "Allow"
		Principal: SCW: "application_id:JOBS"
		Action: [
			"s3:GetBucketLocation",
			"s3:ListBucket",
			"s3:ListBucketMultipartUploads",
			"s3:GetObject",
			"s3:PutObject",
			"s3:DeleteObject",
			"s3:AbortMultipartUpload",
			"s3:ListMultipartUploadParts",
		]
		Resource: [_store, "\(_store)/*"]
	}, {
		Sid:    "whoever-applies"
		Effect: "Allow"
		Principal: SCW: "user_id:APPLIES"
		Action:   ["s3:*"]
		Resource: [_store, "\(_store)/*"]
	}]
})
// The two IDs are only known during an apply, so they go between the pieces.
_storeRulesBefore:  strings.Split(_storeRules, "JOBS")[0]
_storeRulesBetween: strings.Split(strings.Split(_storeRules, "JOBS")[1], "APPLIES")[0]
_storeRulesAfter:   strings.Split(_storeRules, "APPLIES")[1]

infrastructure: {
	// By hand only: no plans on pull requests, no applies on main.
	state: s3: {
		bucket:          "cuenv-state"
		region:          "auto"
		endpoint:        "https://\(_account).r2.cloudflarestorage.com"
		accessKeyId:     schema.#OnePasswordRef & {ref: "op://sa.rawkode.academy/cuenv-state/username"}
		secretAccessKey: schema.#OnePasswordRef & {ref: "op://sa.rawkode.academy/cuenv-state/password"}
		// The state holds the second copy of the passphrase, so keep more than the usual ten versions.
		history: 100
	}

	providers: {
		cloudflare: cloudflare_provider.#Provider
		random:     random_provider.#Provider
		infisical: infisical_provider.#Provider & {
			configuration: {
				host: "https://app.infisical.com"
				auth: universal: {}
			}
		}
		scaleway: scaleway_provider.#Provider & {
			configuration: region: _region
		}
	}

	data: {
		// Whose key applies this. It must be a person's, and not an application's.
		applies: api_key.#DataSource & {
			configuration: access_key: schema.#OnePasswordRef & {ref: "op://rawkode.cloud/scaleway/username"}
		}
		server: baremetal_server.#DataSource & {
			configuration: {
				server_id: _server
				zone:      "fr-par-1"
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
		// A project of its own, because Scaleway limits a key to projects and not to buckets.
		project: account_project.#Resource & {
			configuration: {
				name:            "backups"
				organization_id: infrastructure.data.server.outputs.organization_id
				description:     "Backups of Rawkode Cloud. Nothing else belongs here."
			}
		}

		// Losing what is in this bucket is the end of every backup, so it is never deleted here.
		store: object_bucket.#Resource & {
			configuration: {
				name:                _store
				region:              _region
				project_id:          infrastructure.resources.project.outputs.id
				object_lock_enabled: true
				force_destroy:       false
				// The lock keeps old versions of what Plakar tidies away. They go once it ends.
				lifecycle_rule: [{
					id:                                     "after-the-lock"
					enabled:                                true
					noncurrent_version_expiration:          [{noncurrent_days: _lockedDays + 1}]
					abort_incomplete_multipart_upload_days: 2
				}]
			}
		}
		// Compliance: no key can lift it, not even the owner's.
		store_lock: object_bucket_lock.#Resource & {
			configuration: {
				bucket:     infrastructure.resources.store.outputs.name
				region:     _region
				project_id: infrastructure.resources.project.outputs.id
				rule:       [{default_retention: [{mode: "COMPLIANCE", days: _lockedDays}]}]
			}
		}

		store_rules: object_bucket_policy.#Resource & {
			dependsOn: ["store_lock"]
			configuration: {
				bucket:     infrastructure.resources.store.outputs.name
				region:     _region
				project_id: infrastructure.resources.project.outputs.id
				policy: schema.#Format & {
					parts: [
						_storeRulesBefore,
						infrastructure.resources.store_user.outputs.id,
						_storeRulesBetween,
						infrastructure.data.applies.outputs.user_id,
						_storeRulesAfter,
					]
				}
			}
		}

		// The jobs' key for the store. store_rules narrows what it may do.
		store_user: iam_application.#Resource & {
			configuration: {
				name:            "rawkode-cloud-backups"
				organization_id: infrastructure.data.server.outputs.organization_id
				description:     "The backup jobs on rawkode.cloud"
			}
		}
		store_policy: iam_policy.#Resource & {
			configuration: {
				name:            "rawkode-cloud-backups"
				organization_id: infrastructure.data.server.outputs.organization_id
				application_id:  infrastructure.resources.store_user.outputs.id
				rule: [{
					project_ids: [infrastructure.resources.project.outputs.id]
					permission_set_names: [
						"ObjectStorageBucketsRead",
						"ObjectStorageObjectsRead",
						"ObjectStorageObjectsWrite",
						"ObjectStorageObjectsDelete",
					]
				}]
			}
		}
		store_key: iam_api_key.#Resource & {
			configuration: {
				application_id:     infrastructure.resources.store_user.outputs.id
				default_project_id: infrastructure.resources.project.outputs.id
				description:        "The backup jobs on rawkode.cloud"
			}
		}

		notes: r2_bucket.#Resource & {
			configuration: {
				account_id: _account
				name:       _notes
			}
		}
		// No public r2.dev URL. A new bucket has none; this keeps it that way.
		notes_no_public_url: r2_managed_domain.#Resource & {
			dependsOn: ["notes"]
			configuration: {
				account_id:  _account
				bucket_name: _notes
				enabled:     false
			}
		}

		for folder, _ in _secret {
			"folder_\(folder)": infisical_secret_folder.#Resource & {
				configuration: {
					project_id:       _infisical.projectId
					environment_slug: _infisical.environment
					folder_path:      _infisical.parent
					name:             folder
				}
			}
		}

		// R2's S3 credentials derive from an API token: the access key is its ID, and the secret key
		// is the SHA-256 of its value.
		for k, key in _r2Keys {
			"token_\(k)": account_token.#Resource & {
				configuration: {
					account_id: _account
					name:       "rawkode-cloud-backups-\(k)"
					policies: [{
						effect: "allow"
						resources: json.Marshal({
							"com.cloudflare.edge.r2.bucket.\(_account)_default_\(key.bucket)": "*"
						})
						permission_groups: [{id: _permissions[key.may]}]
					}]
				}
			}
			"access_key_\(k)": infisical_secret.#Resource & {
				dependsOn: ["folder_\(key.folder)"]
				configuration: _secret[key.folder] & {
					name:  "\(key.secret)_ACCESS_KEY"
					value: infrastructure.resources["token_\(k)"].outputs.id
				}
			}
			"secret_key_\(k)": infisical_secret.#Resource & {
				dependsOn: ["folder_\(key.folder)"]
				configuration: _secret[key.folder] & {
					name: "\(key.secret)_SECRET_KEY"
					// Bump value_wo_version after replacing the token.
					value_wo:         schema.#Sha256 & {of: infrastructure.resources["token_\(k)"].outputs.value}
					value_wo_version: 1
				}
			}
		}

		store_access_key: infisical_secret.#Resource & {
			dependsOn: ["folder_backups"]
			configuration: _secret.backups & {
				name:  "STORE_ACCESS_KEY"
				value: infrastructure.resources.store_key.outputs.access_key
			}
		}
		store_secret_key: infisical_secret.#Resource & {
			dependsOn: ["folder_backups"]
			configuration: _secret.backups & {
				name: "STORE_SECRET_KEY"
				// Bump value_wo_version after replacing the key.
				value_wo:         infrastructure.resources.store_key.outputs.secret_key
				value_wo_version: 1
			}
		}

		// The key to every backup. Whoever loses it loses them all, and Plakar can't change it, so
		// never touch these two resources: any change to the first makes a new password.
		// - It is in Infisical and in this project's state, which are at different companies.
		// - `cuenv i destroy` gets no credentials here (env.cue), and deletes this one last.
		// - Stop if a plan shows either as anything but unchanged, once they exist. If it did happen,
		//   take the old password from Infisical's version history or `cuenv i state restore`.
		store_password: random_password.#Resource & {
			configuration: {
				length:  64
				special: false
			}
		}
		// Not write-only, so that a plan shows, and an apply repairs, a change made in Infisical.
		passphrase: infisical_secret.#Resource & {
			dependsOn: ["folder_backups"]
			configuration: _secret.backups & {
				name:  "PLAKAR_PASSPHRASE"
				value: infrastructure.resources.store_password.outputs.result
			}
		}

		cluster_role: infisical_project_role.#Resource & {
			configuration: {
				project_id: _infisical.projectId
				name:       "Rawkode Cloud backups"
				slug:       "rawkode-cloud-backups"
				permissions_v2: [{
					subject: "secrets"
					action:  ["describeSecret", "readValue"]
					conditions: json.Marshal({
						environment: "$eq": _infisical.environment
						secretPath: "$eq":  _secret.backups.folder_path
					})
				}]
			}
		}
		cluster_identity: infisical_project_scoped_identity.#Resource & {
			configuration: {
				project_id: _infisical.projectId
				name:       "rawkode-cloud-backups"
				roles:      [{role_slug: infrastructure.resources.cluster_role.outputs.slug}]
			}
		}
		// No secret, and the cluster's manifests need it.
		cluster_identity_id: infisical_secret.#Resource & {
			dependsOn: ["folder_backups"]
			configuration: _secret.backups & {
				name:  "CLUSTER_IDENTITY_ID"
				value: infrastructure.resources.cluster_identity.outputs.id
			}
		}
		// The service account External Secrets signs in as, like projects/rawkode.cloud's identity.
		cluster_login: infisical_identity_kubernetes_auth.#Resource & {
			configuration: {
				identity_id:                   infrastructure.resources.cluster_identity.outputs.id
				kubernetes_host:               _kubernetesHost
				kubernetes_ca_certificate:     _kubernetesCA
				token_reviewer_mode:           "api"
				allowed_namespaces:            ["external-secrets"]
				allowed_service_account_names: ["infisical"]
				access_token_ttl:              3600
				access_token_max_ttl:          3600
			}
		}
	}
}
