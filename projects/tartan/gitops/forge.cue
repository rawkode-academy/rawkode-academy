package forge

// code.rawkode.dev: Rawkode Academy's forge. People sign in with their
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
	"tartan.rawkode.academy/issues@v0.13.0",
	"tartan.rawkode.academy/issues@v0.14.0",
	"tartan.rawkode.academy/issues@v0.15.0",
	"tartan.rawkode.academy/kanban@v0.4.0",
	"tartan.rawkode.academy/kanban@v0.4.1",
	"tartan.rawkode.academy/kanban@v0.4.2",
	"tartan.rawkode.academy/kanban@v0.4.3",
	"tartan.rawkode.academy/kanban@v0.4.4",
	"tartan.rawkode.academy/kanban@v0.4.5",
	"tartan.rawkode.academy/kanban@v0.4.6",
	"tartan.rawkode.academy/kanban@v0.4.7",
	"tartan.rawkode.academy/kanban@v0.4.8",
	"tartan.rawkode.academy/openspec@v0.1.0",
	"tartan.rawkode.academy/openspec@v0.2.0",
	"tartan.rawkode.academy/openspec@v0.3.0",
	"tartan.rawkode.academy/openspec@v0.4.0",
	"tartan.rawkode.academy/adr@v0.1.0",
	"tartan.rawkode.academy/reviews@v0.1.0",
	"tartan.rawkode.academy/reviews@v0.1.1",
	"tartan.rawkode.academy/reviews@v0.2.0",
	"tartan.rawkode.academy/reviews@v0.2.1",
	"tartan.rawkode.academy/delivery@v0.1.0",
	"tartan.rawkode.academy/delivery@v0.1.1",
	"tartan.rawkode.academy/delivery@v0.1.2",
	"tartan.rawkode.academy/delivery@v0.1.3",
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
	"tartan.rawkode.academy/cuenv-build@v0.7.1",
	"tartan.rawkode.academy/cuenv-build@v0.7.2",
	"tartan.rawkode.academy/cuenv-build@v0.8.0",
	"tartan.rawkode.academy/cuenv-build@v0.9.0",
	"tartan.rawkode.academy/cuenv-build@v0.10.0",
	"tartan.rawkode.academy/pulls@v0.1.0",
	"tartan.rawkode.academy/pulls@v0.2.0",
	"tartan.rawkode.academy/pulls@v0.3.0",
	"tartan.rawkode.academy/pulls@v0.4.0",
	"tartan.rawkode.academy/pulls@v0.5.0",
	"tartan.rawkode.academy/pulls@v0.5.1",
	"tartan.rawkode.academy/pulls@v0.5.2",
	"tartan.rawkode.academy/pulls@v0.6.0",
	"tartan.rawkode.academy/releases@v0.1.0",
	"tartan.rawkode.academy/releases@v0.1.1",
	"tartan.rawkode.academy/releases@v0.2.0",
	"tartan.rawkode.academy/releases@v0.3.0",
	"tartan.rawkode.academy/mirrors@v0.1.0",
	"tartan.rawkode.academy/mirrors@v0.1.2",
	"tartan.rawkode.academy/mirrors@v0.1.3",
	"tartan.rawkode.academy/mirrors@v0.2.0",
	"tartan.rawkode.academy/environments@v0.1.0",
	"tartan.rawkode.academy/environments@v0.2.0",
	"github.com/cuenv/cuenv@v0.86.0",
	"github.com/cuenv/cuenv@v0.92.0",
	"github.com/cuenv/cuenv@v0.94.0",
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

// Native CI on Namespace Compute (docs/ci.mdx). Tartan signs in to Namespace as its own OIDC
// issuer (self_issuer): Namespace fetches /.well-known/openid-configuration and
// /-/oidc/jwks.json from code.rawkode.academy, and its trust relationship admits subject
// "tartan-ci" with audience "federation.namespaceapis.com". The signing key comes from
// Infisical (external-secret.yaml).
// Runner VMs block egress except for the hosts below. The forge and ghcr.io (with its blob host)
// are needed to pull the runner image and report back: without them the container never starts.
// The rest are what `cuenv ci` and the `image` pipeline fetch: CUE modules, the Nix cache, and the
// Tartan Dockerfile's base images, Debian packages, Rust toolchains, crates, npm packages and
// GitHub sources.
// A blocked host is not refused but dropped, so a fetch from one hangs until the deadline.
ci: {
	// For all repositories together. Six builds use 24 vCPU and 48 GB of the Namespace account's 64
	// vCPU and 128 GB, which the GitHub workflows share.
	max_concurrent:        6
	default_deadline_secs: 2700
	// Ids, which stay the same when a repository is renamed or moved.
	allowed_repos: [
		"01m9rnqh7xpjn7v7rm8d6a8tsp", // rawkode-academy/monorepo
		"01m9h4xd3f4ey03vnp6ypt6nds", // applications/antarctical
		"01majcqv776h3mzg57xdvxsd2b", // applications/chinstrap
		"01majcr7he0gk2cavg4xxem2sd", // applications/eloquawk
		"01majcrjb2yyh46wpp3d6h3a6x", // applications/flipper
		"01m9h4xz7fb5vnqwzcft0gewt8", // applications/rockhopper
		"01mam6v8q8zcw14sj4xg6ewd9k", // applications/sough
		"01mam6vqbmsrwrbhzed2yszshz", // applications/dern
		"01maprnx9wcrxx6rd30cc1zzp8", // applications/slog
		"01majcpwtsrhf418f7x8rmf48k", // atproto/alteran
		"01majcs7b93qrseyq5z4p77ksa", // kubernetes/kubectl-ditto
		"01marzzawcvsqxgfnvg8kacy47", // tartan/monorepo
	]
	// projects/tartan/container/ci-pilot/Dockerfile, built and published by the "ci pilot image" job
	// of .github/workflows/tartan-container.yml whenever its inputs change. A release puts the image's
	// digest in place of the tag, so builds change to a new image with the release that builds it.
	runner_image: "ghcr.io/rawkode-academy/tartan/ci-pilot:latest"
	cuenv_pin:    "0.94.0"
	backend: namespace: {
		// Attempts run on the VM itself, with no container: runner_image only supplies the
		// runner's files (see "Running on the VM" in docs/ci.mdx). "container" is the fallback.
		runner:          "vm"
		region_endpoint: "https://eu.compute.namespaceapis.com"
		iam_endpoint:    "https://iam.namespaceapis.com"
		tenant_id:       "tenant_dbjdlqg1sjeoq"
		egress_allowlist: [
			"code.rawkode.dev:443",
			"code.rawkode.academy:443",
			"ghcr.io:443",
			"pkg-containers.githubusercontent.com:443",
			"registry.cue.works:443",
			"cache.nixos.org:443",
			"registry-1.docker.io:443",
			"auth.docker.io:443",
			"production.cloudflare.docker.com:443",
			"production.cloudfront.docker.com:443",
			"docker-images-prod.6aa30f8b08e16409b46e0173d6de2f56.r2.cloudflarestorage.com:443",
			"deb.debian.org:443",
			"index.crates.io:443",
			"static.crates.io:443",
			"static.rust-lang.org:443",
			// The Android SDK and NDK in the dev shells of Dern and Sough.
			"dl.google.com:443",
			"registry.npmjs.org:443",
			// Jobs read their secrets there, signed in with the identity the forge gives them.
			"app.infisical.com:443",
			"github.com:443",
			"codeload.github.com:443",
			"objects.githubusercontent.com:443",
			"release-assets.githubusercontent.com:443",
		]
		auth: {
			kind:     "oidc"
			audience: "federation.namespaceapis.com"
			provider: {
				kind:         "self_issuer"
				// The forge's old address, which Namespace's trust relationship names. It still
				// serves the two documents (http-route.yaml).
				issuer:       "https://code.rawkode.academy"
				subject:      "tartan-ci"
				key_file_env: "TARTAN_CI_OIDC_KEY_FILE"
				ttl_secs:     300
			}
		}
	}
}
