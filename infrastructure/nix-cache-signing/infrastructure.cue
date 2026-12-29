package cuenv

import (
	"github.com/cuenv/cuenv/schema"
	"registry.terraform.io/hashicorp/google:google_provider"
	workload_identity_pool "registry.terraform.io/hashicorp/google/resources/google_iam_workload_identity_pool"
	workload_identity_pool_provider "registry.terraform.io/hashicorp/google/resources/google_iam_workload_identity_pool_provider"
	"registry.terraform.io/hashicorp/google/resources/google_kms_crypto_key"
	"registry.terraform.io/hashicorp/google/resources/google_kms_crypto_key_iam_member"
	"registry.terraform.io/hashicorp/google/resources/google_kms_key_ring"
)

// The key that signs the packages in Tartan's shared Nix cache, and Tartan's login to use it. The
// key never leaves Google, and nothing here is a secret. Tartan's specification is
// openspec/changes/shared-nix-cache in tartan/monorepo.
//
// The Google project, its billing and its APIs (cloudkms, iam, sts) are set up once with gcloud:
// Google answers nothing about a project before those exist.

_account: "0aeb879de8e3cdde5fb3d413025222ce"

// Used for signing and nothing else, so whoever has rights in another project has none here.
_project: "rawkode-tartan-signing"

// Google can't delete or rename a key ring or a key, only destroy what a key holds. A computer
// that trusts the cache knows the key's public half, so replacing `nix-cache` means changing every
// computer.
_keys: {
	"nix-cache":      {deletionPolicy: "PREVENT"}
	"nix-cache-test": {deletionPolicy: "DELETE"}
}

// What Tartan may do with a key: sign, and read the public half. Not create, change or destroy.
_roles: {
	signer: "roles/cloudkms.signer"
	reader: "roles/cloudkms.publicKeyViewer"
}

infrastructure: {
	// By hand only: no plans on pull requests, no applies on main.
	state: s3: {
		bucket:          "cuenv-state"
		region:          "auto"
		endpoint:        "https://\(_account).r2.cloudflarestorage.com"
		accessKeyId:     schema.#OnePasswordRef & {ref: "op://sa.rawkode.academy/cuenv-state/username"}
		secretAccessKey: schema.#OnePasswordRef & {ref: "op://sa.rawkode.academy/cuenv-state/password"}
	}

	providers: google: google_provider.#Provider & {
		configuration: {
			project:               _project
			billing_project:       _project
			user_project_override: true
		}
	}

	resources: {
		tartan: workload_identity_pool.#Resource & {
			configuration: {
				project:                   _project
				workload_identity_pool_id: "tartan"
				display_name:              "Tartan"
			}
		}
		// Tartan signs builds' tokens as the same issuer. Theirs always have a subject that starts
		// with `repo:`, so none of them can sign in here.
		tartan_forge: workload_identity_pool_provider.#Resource & {
			configuration: {
				project:                            _project
				workload_identity_pool_id:          infrastructure.resources.tartan.outputs.workload_identity_pool_id
				workload_identity_pool_provider_id: "forge"
				display_name:                       "Tartan itself"
				attribute_mapping: "google.subject": "assertion.sub"
				attribute_condition: "assertion.sub == 'tartan-signing'"
				// CI keeps the forge's first address as its issuer.
				oidc: [{issuer_uri: "https://code.rawkode.academy"}]
			}
		}

		keys: google_kms_key_ring.#Resource & {
			configuration: {
				project:  _project
				name:     "tartan"
				location: "europe-west4"
			}
		}
		for key, about in _keys {
			"\(key)": google_kms_crypto_key.#Resource & {
				configuration: {
					key_ring: infrastructure.resources.keys.outputs.id
					name:     key
					purpose:  "ASYMMETRIC_SIGN"
					version_template: [{
						// Nix knows only Ed25519.
						algorithm:        "EC_SIGN_ED25519"
						protection_level: "SOFTWARE"
					}]
					deletion_policy: about.deletionPolicy
				}
			}
			for label, role in _roles {
				"\(key)-\(label)": google_kms_crypto_key_iam_member.#Resource & {
					configuration: {
						crypto_key_id: infrastructure.resources[key].outputs.id
						"role":        role
						member: schema.#Format & {
							parts: [
								"principal://iam.googleapis.com/",
								infrastructure.resources.tartan.outputs.name,
								"/subject/tartan-signing",
							]
						}
					}
				}
			}
		}
	}
}
