package cuenv

import "github.com/cuenv/cuenv/schema"

#AcademyProject

// The partner portal's private drafts bucket (projects/collab.rawkode.academy)
// and the two bucket-scoped tokens it signs URLs with. Kept apart from the
// portal so the portal's pull request jobs carry no Infisical identity.
name:        "infrastructure-review-drafts"
displayName: "Review Drafts"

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
