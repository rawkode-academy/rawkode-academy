package cuenv

// Cloudflare ids, declared once. None of them is secret, and contributors who
// build the site have no access to the infrastructure state, so they are plain
// constants rather than infrastructure outputs. wrangler.cue generates both
// Wrangler configs from them, and infrastructure.cue uses _secretsStoreId.
//
// There is deliberately no id for the production D1 database: Wrangler finds
// it by name (`_pdsDbName`) when it migrates and deploys. Worker Previews are
// different: Cloudflare takes a preview's binding ids as written, so they need
// explicit ids.

// The account's default Secrets Store, which holds REPO_KEM_KEY.
_secretsStoreId: "492e5e40b9d64ebeac7e7a77db91ff6e"

// Production. The KV namespace has no name lookup in Wrangler, so it keeps its id.
_pdsDbName:   "rawkode-dev-pds"
_sessionKvId: "3b803cb67d6a495985facb2fb4339790"

// Worker Previews' shared, preview-only resources.
_previewPdsDbName:   "rawkode-dev-pds-preview"
_previewPdsDbId:     "0ea1d366-4b53-4fec-a30b-0d6cd6108a1f"
_previewSessionKvId: "3f486f9aa91a40bf8ee5bc7701c6601a"
