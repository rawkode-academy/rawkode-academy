package forge

// The rehearsal at code.rawkode.dev: forge.cue without native CI, so it starts nothing
// outside the cluster. Delete it when the forge moves here.
//
// People sign in with their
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
	"tartan.rawkode.academy/issues@v0.12.0",
	"tartan.rawkode.academy/kanban@v0.4.0",
	"tartan.rawkode.academy/kanban@v0.4.1",
	"tartan.rawkode.academy/kanban@v0.4.2",
	"tartan.rawkode.academy/kanban@v0.4.3",
	"tartan.rawkode.academy/kanban@v0.4.4",
	"tartan.rawkode.academy/kanban@v0.4.5",
	"tartan.rawkode.academy/openspec@v0.1.0",
	"tartan.rawkode.academy/openspec@v0.2.0",
	"tartan.rawkode.academy/adr@v0.1.0",
	"tartan.rawkode.academy/reviews@v0.1.0",
	"tartan.rawkode.academy/reviews@v0.1.1",
	"tartan.rawkode.academy/delivery@v0.1.0",
	"tartan.rawkode.academy/delivery@v0.1.1",
	"tartan.rawkode.academy/cuenv-build@v0.1.0",
	"tartan.rawkode.academy/cuenv-build@v0.2.0",
	"tartan.rawkode.academy/cuenv-build@v0.3.0",
	"tartan.rawkode.academy/cuenv-build@v0.4.0",
	"tartan.rawkode.academy/cuenv-build@v0.5.0",
	"tartan.rawkode.academy/cuenv-build@v0.5.1",
	"tartan.rawkode.academy/cuenv-build@v0.5.2",
	"tartan.rawkode.academy/cuenv-build@v0.5.3",
	"tartan.rawkode.academy/cuenv-build@v0.6.0",
	"tartan.rawkode.academy/cuenv-build@v0.6.1",
	"tartan.rawkode.academy/cuenv-build@v0.7.0",
	"tartan.rawkode.academy/pulls@v0.1.0",
	"tartan.rawkode.academy/pulls@v0.2.0",
	"tartan.rawkode.academy/pulls@v0.3.0",
	"tartan.rawkode.academy/pulls@v0.4.0",
	"tartan.rawkode.academy/pulls@v0.5.0",
	"tartan.rawkode.academy/pulls@v0.5.1",
	"tartan.rawkode.academy/pulls@v0.5.2",
	"tartan.rawkode.academy/releases@v0.1.0",
	"tartan.rawkode.academy/releases@v0.1.1",
	"tartan.rawkode.academy/releases@v0.2.0",
	"tartan.rawkode.academy/mirrors@v0.1.0",
	"tartan.rawkode.academy/mirrors@v0.1.2",
	"tartan.rawkode.academy/mirrors@v0.1.3",
	"tartan.rawkode.academy/mirrors@v0.2.0",
	"tartan.rawkode.academy/environments@v0.1.0",
	"github.com/cuenv/cuenv@v0.86.0",
	"github.com/cuenv/cuenv@v0.92.0",
]

auth: oidc: "rawkode-academy": {
	issuer:    "https://id.rawkode.academy"
	client_id: "tartan"
	name:      "Rawkode Academy"
	public:    true
	// GitHub usernames, which the identity service checks at every sign-in.
	usernames: true
}

// David's Rawkode Academy subject, from GET /-/api/me under `identities`.
owners: ["rawkode-academy:sub:HmYDQjc3JVFo7visJIL5FneGFzNAJjDT"]
readers:      "signed_in"
participants: "signed_in"

// Crawlers that ask for every file at every commit although robots.txt disallows it. ExaSearchBot
// made over 99% of the forge's page requests on 2026-12-23.
refused_crawlers: ["ExaSearchBot"]
