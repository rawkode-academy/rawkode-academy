@extern(embed)

package cuenv

import (
	"encoding/json"

	"github.com/cuenv/cuenv/schema"
	"registry.terraform.io/cloudflare/cloudflare:cloudflare_provider"
	"registry.terraform.io/hashicorp/random:random_provider"
	"registry.terraform.io/infisical/infisical:infisical_provider"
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
)

// What OpenClaw on rawkode.cloud needs from outside the cluster
// (projects/rawkode.cloud/gitops/config/openclaw):
//
// - a private R2 bucket for the hourly copies of its data, and a token for that bucket alone.
// - a folder in Infisical with the bucket's credentials and the passphrase that encrypts the copies.
// - an identity the cluster signs in to Infisical as, which can read that folder and nothing else.
//   Its ID goes in projects/rawkode.cloud/gitops/config/secrets.yaml.
//
// The ChatGPT sign-in isn't here: OpenClaw renews it by itself and keeps it with its data.

_account: "0aeb879de8e3cdde5fb3d413025222ce"
_bucket:  "rawkode-cloud-openclaw"

_infisical: {
	projectId:   "6575a392d7a5ef0555ade86b"
	environment: "production"
	parent:      "/projects/rawkode-cloud"
	folder:      "openclaw"
	path:        "\(parent)/\(folder)"
}

_kubernetesHost: "https://kubernetes.rawkode.cloud:6443"
// The same certificate as in projects/rawkode.cloud/kubeconfig.yaml, which CUE can't read from here.
_kubernetesCA: string @embed(file=kubernetes-ca.crt, type=text)

_openclawSecret: {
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

		// The folder above also holds the cluster's admin credentials, so OpenClaw has its own.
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
			configuration: _openclawSecret & {
				name:  "R2_ACCESS_KEY_ID"
				value: infrastructure.resources.token.outputs.id
			}
		}
		secret_key: infisical_secret.#Resource & {
			dependsOn: ["folder"]
			configuration: _openclawSecret & {
				name: "R2_SECRET_ACCESS_KEY"
				// Bump value_wo_version after replacing the token.
				value_wo:         schema.#Sha256 & {of: infrastructure.resources.token.outputs.value}
				value_wo_version: 1
			}
		}

		// Without it no copy can be read, so never touch these two resources: any change to the first
		// makes a new passphrase.
		// - It is in Infisical and in this project's state, which are at different companies.
		// - `cuenv i destroy` gets no credentials here (env.cue).
		// - Stop if a plan shows either as anything but unchanged, once they exist. If it did happen,
		//   take the old one from Infisical's version history or `cuenv i state restore`.
		copies_password: random_password.#Resource & {
			configuration: {
				length:  64
				special: false
			}
		}
		// Not write-only, so that a plan shows, and an apply repairs, a change made in Infisical.
		passphrase: infisical_secret.#Resource & {
			dependsOn: ["folder"]
			configuration: _openclawSecret & {
				name:  "OPENCLAW_STORAGE_PASSPHRASE"
				value: infrastructure.resources.copies_password.outputs.result
			}
		}

		cluster_role: infisical_project_role.#Resource & {
			configuration: {
				project_id: _infisical.projectId
				name:       "Rawkode Cloud OpenClaw"
				slug:       "rawkode-cloud-openclaw"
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
				name:       "rawkode-cloud-openclaw"
				roles:      [{role_slug: infrastructure.resources.cluster_role.outputs.slug}]
			}
		}
		// No secret, and the cluster's manifests need it.
		cluster_identity_id: infisical_secret.#Resource & {
			dependsOn: ["folder"]
			configuration: _openclawSecret & {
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
