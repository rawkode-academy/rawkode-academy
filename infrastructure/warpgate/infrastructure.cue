@extern(embed)

package cuenv

import (
	"encoding/json"

	"github.com/cuenv/cuenv/schema"
	"registry.terraform.io/cloudflare/cloudflare:cloudflare_provider"
	"registry.terraform.io/infisical/infisical:infisical_provider"
	account_token "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_account_token"
	permission_groups "registry.terraform.io/cloudflare/cloudflare/data/cloudflare_account_api_token_permission_groups_list"
	r2_bucket "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_r2_bucket"
	r2_managed_domain "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_r2_managed_domain"
	infisical_identity_kubernetes_auth "registry.terraform.io/infisical/infisical/resources/infisical_identity_kubernetes_auth"
	infisical_project_role "registry.terraform.io/infisical/infisical/resources/infisical_project_role"
	infisical_project_scoped_identity "registry.terraform.io/infisical/infisical/resources/infisical_project_scoped_identity"
	infisical_secret "registry.terraform.io/infisical/infisical/resources/infisical_secret"
	infisical_secret_folder "registry.terraform.io/infisical/infisical/resources/infisical_secret_folder"
)

// What Warpgate on rawkode.cloud needs from outside the cluster
// (projects/rawkode.cloud/gitops/config/warpgate):
//
// - a private R2 bucket, the home of its database, and a token for that bucket alone.
// - a folder in Infisical with the bucket's credentials, the key that encrypts what Warpgate
//   stores, and the secret of its Academy client.
// - an identity the cluster signs in to Infisical as, which can read that folder and nothing else.
//   Its ID goes in projects/rawkode.cloud/gitops/config/secrets.yaml.

_account: "0aeb879de8e3cdde5fb3d413025222ce"
_bucket:  "rawkode-cloud-warpgate"

_infisical: {
	projectId:   "6575a392d7a5ef0555ade86b"
	environment: "production"
	parent:      "/projects/rawkode-cloud"
	folder:      "warpgate"
	path:        "\(parent)/\(folder)"
}

_kubernetesHost: "https://kubernetes.rawkode.cloud:6443"
// The same certificate as in projects/rawkode.cloud/kubeconfig.yaml, which CUE can't read from here.
_kubernetesCA: string @embed(file=kubernetes-ca.crt, type=text)

_warpgateSecret: {
	workspace_id: _infisical.projectId
	env_slug:     _infisical.environment
	folder_path:  _infisical.path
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

// Runs on the computer that applies.
_random: schema.#WriteOnly & schema.#ExecSecret & {command: "sh"}

infrastructure: {
	// By hand only: no plans on pull requests, no applies on main.
	state: s3: {
		bucket:          "cuenv-state"
		region:          "auto"
		endpoint:        "https://\(_account).r2.cloudflarestorage.com"
		accessKeyId:     schema.#OnePasswordRef & {ref: "op://sa.rawkode.academy/cuenv-state/username"}
		secretAccessKey: schema.#OnePasswordRef & {ref: "op://sa.rawkode.academy/cuenv-state/password"}
	}

	providers: {
		cloudflare: cloudflare_provider.#Provider
		infisical: infisical_provider.#Provider & {
			configuration: {
				host: "https://app.infisical.com"
				auth: universal: {}
			}
		}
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

		token: account_token.#Resource & {
			configuration: {
				account_id: _account
				name:       _bucket
				policies: [{
					effect: "allow"
					resources: json.Marshal({
						"com.cloudflare.edge.r2.bucket.\(_account)_default_\(_bucket)": "*"
					})
					permission_groups: [
						{id: _permissions.workersR2StorageBucketItemWrite},
						{id: _permissions.workersR2StorageBucketItemRead},
					]
				}]
			}
		}

		// The folder above also holds the cluster's admin credentials, so Warpgate has its own.
		folder: infisical_secret_folder.#Resource & {
			configuration: {
				project_id:       _infisical.projectId
				environment_slug: _infisical.environment
				folder_path:      _infisical.parent
				name:             _infisical.folder
			}
		}

		// R2's S3 credentials derive from an API token: the access key is its ID, and the secret
		// key is the SHA-256 of its value.
		access_key: infisical_secret.#Resource & {
			dependsOn: ["folder"]
			configuration: _warpgateSecret & {
				name:  "WARPGATE_S3_ACCESS_KEY"
				value: infrastructure.resources.token.outputs.id
			}
		}
		secret_key: infisical_secret.#Resource & {
			dependsOn: ["folder"]
			configuration: _warpgateSecret & {
				name: "WARPGATE_S3_SECRET_KEY"
				// Bump value_wo_version after replacing the token.
				value_wo:         schema.#Sha256 & {of: infrastructure.resources.token.outputs.value}
				value_wo_version: 1
			}
		}

		// Never replace this one: Warpgate can't read its database with another key, nor any copy
		// of it in the bucket.
		encryption_key: infisical_secret.#Resource & {
			dependsOn: ["folder"]
			configuration: _warpgateSecret & {
				name:             "WARPGATE_ENCRYPTION_KEY"
				value_wo:         _random & {args: ["-c", "head -c 32 /dev/urandom | base64 | tr -d '\\n'"]}
				value_wo_version: 1
			}
		}

		// Shared with Academy's identity Worker, which needs the same value. Bump
		// value_wo_version to rotate it, apply, and run academy.sh.
		client_secret: infisical_secret.#Resource & {
			dependsOn: ["folder"]
			configuration: _warpgateSecret & {
				name:             "RAWKODE_CLOUD_WARPGATE_SECRET"
				value_wo:         _random & {args: ["-c", "od -An -N32 -tx1 /dev/urandom | tr -d ' \\n'"]}
				value_wo_version: 1
			}
		}

		cluster_role: infisical_project_role.#Resource & {
			configuration: {
				project_id: _infisical.projectId
				name:       "Rawkode Cloud Warpgate"
				slug:       "rawkode-cloud-warpgate"
				permissions_v2: [{
					subject: "secrets"
					action:  ["describeSecret", "readValue"]
					conditions: json.Marshal({
						environment: "$eq": _infisical.environment
						secretPath: "$eq":  _infisical.path
					})
				}]
			}
		}
		cluster_identity: infisical_project_scoped_identity.#Resource & {
			configuration: {
				project_id: _infisical.projectId
				name:       "rawkode-cloud-warpgate"
				roles:      [{role_slug: infrastructure.resources.cluster_role.outputs.slug}]
			}
		}
		// No secret. academy.sh prints it.
		cluster_identity_id: infisical_secret.#Resource & {
			dependsOn: ["folder"]
			configuration: _warpgateSecret & {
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
