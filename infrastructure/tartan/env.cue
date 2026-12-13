package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

// Tartan's R2 bucket (projects/tartan): Git objects, the forge's CUE registry
// and extension packages, with the bucket-scoped token the forge uses. Kept
// apart from projects/tartan so its pull request jobs carry no Infisical identity.
name:        "infrastructure-tartan"
displayName: "Tartan"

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
