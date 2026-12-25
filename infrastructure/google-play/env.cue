package cuenv

import "github.com/cuenv/cuenv/schema"

// Run by hand, with your own Google login (`gcloud auth application-default login`) and 1Password
// credentials. Kept apart from infrastructure/bootstrap so that an apply there never needs Google.
_ownEnvironment:     true
_ownCloudflareToken: true

schema.#Project & {
	name:        "infrastructure-google-play"
	displayName: "Google Play"
}
