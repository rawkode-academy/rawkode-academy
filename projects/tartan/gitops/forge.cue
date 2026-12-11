package forge

// code.rawkode.academy: Rawkode Academy's forge. People sign in with their
// Rawkode Academy account (id.rawkode.academy), which registers the forge as
// the public PKCE client `tartan`, so it needs no client secret.

sources: "tartan.rawkode.academy": "ghcr.io/rawkode-academy/tartan/modules"
// Older versions stay listed while repositories still pin them in cue.mod/module.cue.
modules: [
	"tartan.rawkode.academy/types@v0.2.0",
	"tartan.rawkode.academy/issues@v0.9.0",
	"tartan.rawkode.academy/issues@v0.10.0",
	"tartan.rawkode.academy/issues@v0.11.0",
	"tartan.rawkode.academy/kanban@v0.4.0",
	"tartan.rawkode.academy/kanban@v0.4.1",
	"tartan.rawkode.academy/kanban@v0.4.2",
]

auth: oidc: "rawkode-academy": {
	issuer:    "https://id.rawkode.academy"
	client_id: "tartan"
	name:      "Rawkode Academy"
	public:    true
}

// David's Rawkode Academy subject, from GET /-/api/me under `identities`.
owners: ["rawkode-academy:sub:HmYDQjc3JVFo7visJIL5FneGFzNAJjDT"]
readers:      "signed_in"
participants: "signed_in"
