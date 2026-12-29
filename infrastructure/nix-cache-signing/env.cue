package cuenv

import "github.com/cuenv/cuenv/schema"

// Run by hand, with your own Google login (`gcloud auth login`) and 1Password credentials.
_ownEnvironment:     true
_ownCloudflareToken: true

schema.#Project & {
	name:        "infrastructure-nix-cache-signing"
	displayName: "Nix cache signing"

	// The login of gcloud itself, as in infrastructure/bootstrap for GitHub: it can make a project
	// before there is one to count its requests against.
	env: GOOGLE_OAUTH_ACCESS_TOKEN: {
		value: schema.#ExecSecret & {command: "gcloud", args: ["auth", "print-access-token"]}
		policies: [{allowInfrastructure: ["plan", "apply", "import", "destroy"]}]
	}
}
