package forge

// code.rawkode.academy: Rawkode Academy's forge. People sign in with their
// Rawkode Academy account (id.rawkode.academy), which registers the forge as
// the public PKCE client `tartan`, so it needs no client secret.

sources: "tartan.rawkode.academy": "ghcr.io/rawkode-academy/tartan/modules"
modules: [
	"tartan.rawkode.academy/types@v0.2.0",
	"tartan.rawkode.academy/issues@v0.9.0",
	"tartan.rawkode.academy/kanban@v0.4.0",
]

auth: oidc: "rawkode-academy": {
	issuer:    "https://id.rawkode.academy"
	client_id: "tartan"
	name:      "Rawkode Academy"
	public:    true
}

// Swap this for `rawkode-academy:sub:<id>` once signed in: GET /-/api/me shows
// the subject under `identities`.
owners: ["rawkode-academy:email:david@rawkode.academy"]
readers:      "signed_in"
participants: "signed_in"
