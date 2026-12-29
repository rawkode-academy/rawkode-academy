package cuenv

import "github.com/cuenv/cuenv/schema"

// Run by hand, with your own Google login (`gcloud auth login --update-adc`) and 1Password
// credentials.
_ownEnvironment:     true
_ownCloudflareToken: true

schema.#Project & {
	name:        "infrastructure-nix-cache-signing"
	displayName: "Nix cache signing"
}
