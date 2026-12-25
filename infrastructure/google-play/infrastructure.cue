package cuenv

import (
	"github.com/cuenv/cuenv/schema"
	"registry.terraform.io/hashicorp/google:google_provider"
	workload_identity_pool "registry.terraform.io/hashicorp/google/resources/google_iam_workload_identity_pool"
	workload_identity_pool_provider "registry.terraform.io/hashicorp/google/resources/google_iam_workload_identity_pool_provider"
	"registry.terraform.io/hashicorp/google/resources/google_project_service"
	"registry.terraform.io/hashicorp/google/resources/google_service_account"
	"registry.terraform.io/hashicorp/google/resources/google_service_account_iam_member"
)

// The Google service accounts that release apps to Google Play, without keys: a release job on
// Tartan trades its own short-lived token for its app's account.
//
// Google Play has its own permissions, which this can't give. Invite each new account by hand in
// the Play Console (Users and permissions), for its own app only.
//
// Dern's and Sough's accounts are older, made by hand, and sign in with keys kept in Infisical.

_account: "0aeb879de8e3cdde5fb3d413025222ce"
_project: "rawkode-academy-android-apps"

// Each app's repository on Tartan, by the id that survives a rename and is never used again.
_apps: {
	slog: {title: "Slog", repositoryId: "01maprnx9wcrxx6rd30cc1zzp8"}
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
		// Trading a token needs the first three, and releasing needs the last.
		for label, api in {
			iam:              "iam.googleapis.com"
			credentials:      "iamcredentials.googleapis.com"
			sts:              "sts.googleapis.com"
			androidpublisher: "androidpublisher.googleapis.com"
		} {
			"\(label)_api": google_project_service.#Resource & {
				configuration: {
					project:            _project
					service:            api
					disable_on_destroy: false
				}
			}
		}

		tartan: workload_identity_pool.#Resource & {
			dependsOn: ["iam_api"]
			configuration: {
				project:                   _project
				workload_identity_pool_id: "tartan"
				display_name:              "Tartan"
			}
		}
		// Only jobs on main that the Environments rules let into production. Tartan's token has
		// no `environment` otherwise, and Google refuses it.
		tartan_jobs: workload_identity_pool_provider.#Resource & {
			configuration: {
				project:                            _project
				workload_identity_pool_id:          infrastructure.resources.tartan.outputs.workload_identity_pool_id
				workload_identity_pool_provider_id: "jobs"
				display_name:                       "Tartan jobs"
				attribute_mapping: {
					"google.subject":          "assertion.sub"
					"attribute.repository_id": "assertion.repository_id"
				}
				attribute_condition: "assertion.ref == 'refs/heads/main' && assertion.environment == 'production'"
				// CI keeps the forge's first address as its issuer.
				oidc: [{issuer_uri: "https://code.rawkode.academy"}]
			}
		}

		for app, about in _apps {
			"\(app)_publisher": google_service_account.#Resource & {
				dependsOn: ["iam_api"]
				configuration: {
					project:      _project
					account_id:   "\(app)-publisher"
					display_name: "\(about.title) publisher"
					description:  "Releases \(about.title) to Google Play from Tartan"
				}
			}
			"\(app)_publisher_login": google_service_account_iam_member.#Resource & {
				configuration: {
					service_account_id: infrastructure.resources["\(app)_publisher"].outputs.name
					role:               "roles/iam.workloadIdentityUser"
					member: schema.#Format & {parts: [
						"principalSet://iam.googleapis.com/",
						infrastructure.resources.tartan.outputs.name,
						"/attribute.repository_id/\(about.repositoryId)",
					]}
				}
			}
		}
	}
}
