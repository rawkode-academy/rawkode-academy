package forge

// code.rawkode.academy: Rawkode Academy's forge. People sign in with their
// Rawkode Academy account (id.rawkode.academy), which registers the forge as
// the public PKCE client `tartan`, so it needs no client secret.

sources: {
	"tartan.rawkode.academy": "ghcr.io/rawkode-academy/tartan/modules"
	// cuenv's schema, which monorepos' env.cue files import; the forge needs it to find their
	// projects. cuenv publishes to the Central Registry.
	"github.com/cuenv": "registry.cue.works"
}
// Older versions stay listed while repositories still pin them in cue.mod/module.cue.
modules: [
	"tartan.rawkode.academy/types@v0.2.0",
	"tartan.rawkode.academy/types@v0.2.1",
	"tartan.rawkode.academy/issues@v0.9.0",
	"tartan.rawkode.academy/issues@v0.10.0",
	"tartan.rawkode.academy/issues@v0.11.0",
	"tartan.rawkode.academy/issues@v0.11.1",
	"tartan.rawkode.academy/kanban@v0.4.0",
	"tartan.rawkode.academy/kanban@v0.4.1",
	"tartan.rawkode.academy/kanban@v0.4.2",
	"tartan.rawkode.academy/kanban@v0.4.3",
	"tartan.rawkode.academy/openspec@v0.1.0",
	"tartan.rawkode.academy/openspec@v0.2.0",
	"tartan.rawkode.academy/adr@v0.1.0",
	"tartan.rawkode.academy/reviews@v0.1.0",
	"tartan.rawkode.academy/delivery@v0.1.0",
	"github.com/cuenv/cuenv@v0.86.0",
	"github.com/cuenv/cuenv@v0.91.1",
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

// Repositories may mirror themselves to rawkode-academy's GitHub repositories (`mirrors` in their
// tartan.cue). The token is TARTAN_MIRROR_GITHUB_TOKEN, from Infisical (/projects/tartan): a
// fine-grained token with Contents read and write on those repositories.
mirrors: github: allow: ["https://github.com/rawkode-academy/"]
