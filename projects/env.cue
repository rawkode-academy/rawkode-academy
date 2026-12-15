package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Base...

// The root env.cue declares _ownEnvironment; a project that sets it inherits
// none of these values.
if _ownEnvironment == _|_ {
	env: {
		AUTH_SECRET:                "dummy-for-cli"
		GITHUB_OAUTH_CLIENT_ID:     "dummy"
		GITHUB_OAUTH_CLIENT_SECRET: "dummy"

		environment: production: {
			AUTH_SECRET: schema.#OnePasswordRef & {ref: "op://sa.rawkode.academy/identity/auth-token"}
			GITHUB_OAUTH_CLIENT_ID: schema.#OnePasswordRef & {ref: "op://sa.rawkode.academy/identity/github-oauth/client-id"}
		}
	}
}
