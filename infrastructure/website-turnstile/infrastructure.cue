package cuenv

import (
	"registry.terraform.io/cloudflare/cloudflare:cloudflare_provider"
	"registry.terraform.io/infisical/infisical:infisical_provider"
	turnstile_widget "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_turnstile_widget"
	infisical_secret "registry.terraform.io/infisical/infisical/resources/infisical_secret"
)

// Cloudflare Turnstile for the website's partnership enquiry form
// (projects/rawkode.academy/website, "Support Our Work"). Bots were submitting
// the form and every submission is emailed to David. The widget's site key and
// secret key are written to the website's Infisical folder, and the website's
// deploy uploads them as Worker secrets. The server checks the token with
// Siteverify before it sends any email.
//
// The widget accepts the production host and the account's workers.dev
// subdomain, which serves pull request previews. infrastructure/bootstrap
// already lets this identity write the website's folder.

_account:        "0aeb879de8e3cdde5fb3d413025222ce"
_secretsFolder:  "/projects/rawkode-academy/website"

_websiteSecret: {
	workspace_id: _infisicalSecret.projectId
	env_slug:     _infisicalSecret.environment
	folder_path:  _secretsFolder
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

	resources: {
		enquiry_widget: turnstile_widget.#Resource & {
			configuration: {
				account_id: _account
				name:       "Rawkode Academy partnership enquiries"
				domains: ["rawkode.academy", "rawkodeacademy.workers.dev"]
				mode: "managed"
			}
		}

		turnstile_site_key: infisical_secret.#Resource & {
			configuration: _websiteSecret & {
				name:  "TURNSTILE_SITE_KEY"
				value: infrastructure.resources.enquiry_widget.outputs.sitekey
			}
		}
		turnstile_secret_key: infisical_secret.#Resource & {
			configuration: _websiteSecret & {
				name:  "TURNSTILE_SECRET_KEY"
				value: infrastructure.resources.enquiry_widget.outputs.secret
			}
		}
	}
}
