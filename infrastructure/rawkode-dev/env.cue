package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

// rawkode.dev's ATProto Spaces KEM key in the Cloudflare Secrets Store
// (projects/rawkode.dev). Kept apart from the site so its deploy and pull
// request jobs carry no Infisical identity.
name: "infrastructure-rawkode-dev"

_ciInfisicalInfrastructure: true
