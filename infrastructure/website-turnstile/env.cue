package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

// The Turnstile widget that guards the website's partnership enquiry form.
// Kept apart from the website so its pull request jobs carry no Infisical
// identity with write access.
name:        "infrastructure-website-turnstile"
displayName: "Website Turnstile"

_ciInfisicalInfrastructure: true

let _infrastructure = [{allowInfrastructure: ["plan", "apply", "import", "destroy"]}]

env: {
	// cuenv withholds Infisical credentials from providers unless the project
	// passes them explicitly. The Infisical provider logs in with these; in CI
	// the Infisical OIDC contributor sets them.
	INFISICAL_AUTH_JWT: {
		value: schema.#ExecSecret & {command: "printenv", args: ["INFISICAL_AUTH_JWT"]}
		policies: _infrastructure
	}
	INFISICAL_MACHINE_IDENTITY_ID: {
		value: schema.#ExecSecret & {command: "printenv", args: ["INFISICAL_MACHINE_IDENTITY_ID"]}
		policies: _infrastructure
	}
}
