package tartan

image: "assets/icon.svg"

// Tartan's configuration for this repository: the Issues extension, with a `type` for every
// issue, and the repository's GitHub labels as a `labels` property so imported issues keep
// them. Every cuenv project gets the same Issues as its own (`projects`), so issues can be
// moved to the project they belong to. The repository is already a CUE module (cuenv), so this
// spells the installation out rather than importing tartan.rawkode.academy/issues.
let issues = extensions."issues.tartan.rawkode.academy"

extensions: "issues.tartan.rawkode.academy": {
	id:      "issues.tartan.rawkode.academy"
	version: "0.13.0"
	settings: properties: {
		// What an issue is. No default: an issue without one has not been sorted yet.
		type: {
			name:    "type"
			kind:    "select"
			label:   "Type"
			options: ["idea", "feature", "bug", "task"]
			labels: {
				idea:    "Idea"
				feature: "Feature"
				bug:     "Bug"
				task:    "Task"
			}
		}
		labels: {
			name:  "labels"
			kind:  "multiselect"
			label: "Labels"
			options: [
				"automated",
				"Backend",
				"cncf-sync",
				"codex",
				"codex-automation",
				"content",
				"dependencies",
				"DevEx",
				"Documentation",
				"Enhancement",
				"Failed compliance check",
				"Friction",
				"Frontend",
				"go",
				"Good First Issue",
				"javascript",
				"Mobile",
				"needs-review",
				"news",
				"Plane",
				"Podcast: Chevron7",
				"Possible security concern",
				"python",
				"python:uv",
				"Review effort 1/5",
				"Review effort 2/5",
				"Review effort 3/5",
				"Review effort 4/5",
				"Review effort 5/5",
				"rust",
				"SEO",
			]
		}
	}
}

projects: extensions: "issues.tartan.rawkode.academy": issues

// Delivery follows the Issues installed here and the Reviews in approvals.cue.
extensions: "delivery.tartan.rawkode.academy": {
	version:  "0.1.6"
	settings: {}
}

// Pull requests land branches on main, and nothing else moves it: a push is refused. People who
// administer the forge may still push, so that a mistake here can be fixed. Fast-forward is for
// catching up with commits that were merged on GitHub.
extensions: "pulls.tartan.rawkode.academy": {
	version: "0.8.3"
	settings: {
		protected:  ["main"]
		strategies: ["rebase", "squash", "fast_forward"]
		// The services' tests and builds. It reports on every push, also when a change
		// touches none of them.
		checks: [{project: "academy-service-checks", pipeline: "check"}]
	}
}

// A pull request that touches a project's specifications opens on the specification.
extensions: "openspec.tartan.rawkode.academy": {
	version:  "0.4.0"
	settings: {}
}

// Monorepo-wide architecture decision records, in MADR format.
extensions: "adr.tartan.rawkode.academy": {
	version: "0.1.0"
	settings: path: "docs/decisions"
}

// Cuenv Build shows every CI run of this repository's Tartan pipelines: queued, running,
// failed and passed, with each attempt and why it failed, and live, the task graph cuenv runs
// with each task's state, cache result, time and output. Installed on every cuenv project
// too, so each project has Builds of its own; the repository's tab shows them all.
//
// A run whose files are the same as in one that passed gets no machine.
extensions: "cuenv-build.tartan.rawkode.academy": {
	version: "0.12.1"
	settings: {
		// A schedule that fails, such as a check's nightly run or a monitor, opens an issue of the
		// repository that links to the run. Later failures comment at most once a day, and passing
		// closes it. Not on the projects too, or each failure would open two.
		scheduleIssues: true
	}
}

projects: extensions: "cuenv-build.tartan.rawkode.academy": {
	version:  "0.12.1"
	settings: {}
}

// A pipeline that names one of these environments starts only from its branches, one run at a time,
// and reaches its hosts besides those every run may. Infisical gives each environment's secrets to
// the runs in it: see infrastructure/bootstrap.
extensions: "environments.tartan.rawkode.academy": {
	version: "0.3.3"
	settings: environments: {
		production: hosts: [
			"api.cloudflare.com",
			// The analytics lake: its catalog, and the bucket with its data files.
			"catalog.cloudflarestorage.com",
			"0aeb879de8e3cdde5fb3d413025222ce.r2.cloudflarestorage.com",
			// The website's deploy builds its pages from the API gateway, and purges
			// its content caches through the site, as the GitHub deploy does.
			"api.rawkode.academy",
			"rawkode.academy",
			// Prerendered pages pass remote cover images to Astro, which downloads them at build time.
			"content.rawkode.academy",
			// YouTube analytics verify/inspect query the analytics lake over Basin SQL,
			// and verify/plan/apply call the analytics and sync Workers directly.
			"api.sql.cloudflarestorage.com",
			"rawkode-academy-youtube-analytics.rawkodeacademy.workers.dev",
			"rawkode-academy-youtube-sync.rawkodeacademy.workers.dev",
			// rawkode-dev post-deploy verification checks /health and /.well-known/did.json.
			"rawkode.dev",
			// Cloudflare Containers managed registry for rootless BuildKit image pushes.
			"registry.cloudflare.com",
		]
		// For building images, which gets no secrets: Go modules and Ubuntu packages.
		images: hosts: [
			"proxy.golang.org",
			"sum.golang.org",
			// The Go proxy sends larger modules from there.
			"storage.googleapis.com",
			"archive.ubuntu.com",
			"security.ubuntu.com",
		]
		// Only the main-only pilot build fetches locked provider schemas.
		// No production, infrastructure or Infisical grants.
		"pilot-build": hosts: ["registry.terraform.io", "releases.hashicorp.com"]
		// The scheduled monitors read the Workers' public /status pages, the telemetry collector, and Tartan's public /-/ci/checks endpoint for the website deploy, and nothing else. No secrets.
		monitoring: hosts: [
			"rawkode-academy-youtube-analytics.rawkodeacademy.workers.dev",
			"rawkode-academy-youtube-sync.rawkodeacademy.workers.dev",
			"platform-video-updates.rawkodeacademy.workers.dev",
			"telemetry.rawkode.tools",
			// The website's daily deploy monitor reads Tartan's public /-/ci/checks endpoint.
			"code.rawkode.dev",
		]
		// The website build prerenders its pages from the API gateway, and fetches
		// remote cover images, pre-rendered D2 SVGs, and English VTT captions
		// (watch/[...slug].astro) from the content CDN. Its fonts come from
		// packages it already installs. No secrets. Pull requests may run it.
		"site-build": {
			branches: ["*"]
			hosts:    ["api.rawkode.academy", "content.rawkode.academy"]
		}
		infrastructure: {
			branches: ["main"]
			approval: true
			hosts:    _infrastructureHosts
		}
		// Read-only infrastructure plans on trusted branches. Tartan's trust tier
		// blocks untrusted contributors and fork pull requests from entering this
		// environment or minting an OIDC token; the `tartan-read-only` Infisical
		// identity binds `repository_id`, `environment: "infrastructure-plan"`,
		// and `pipeline: "infrastructure-plan"`, and `read_only_role` excludes
		// `/projects/tartan`.
		"infrastructure-plan": {
			branches: ["*"]
			hosts:    _infrastructureHosts
		}
	}
}

_infrastructureHosts: [
	"api.cloudflare.com",
	"cuenv-state.0aeb879de8e3cdde5fb3d413025222ce.r2.cloudflarestorage.com",
	"registry.terraform.io",
	"releases.hashicorp.com",
]

// Main, and the tags on it, are copied to GitHub after every push. A rebased main is copied too,
// unless somebody else changed it on GitHub. The deploy key is in the repository's Settings.
extensions: "mirrors.tartan.rawkode.academy": {
	version: "0.2.0"
	settings: mirrors: github: {
		url:  "git@github.com:rawkode-academy/rawkode-academy.git"
		push: "force-with-lease"
	}
}

// Releases of the repository as a whole: a version, its notes and its Git tag (`v1.2.0`). A
// project that releases on its own installs it in its own tartan.cue.
extensions: "releases.tartan.rawkode.academy": {
	version:  "0.3.0"
	settings: {}
}

// Who besides the forge's owners may do what here, by GitHub username. Contributors push
// branches and open pull requests; main stays closed to them.
access: {
	roles: contributor: permissions: ["branches.push", "pulls.open", "builds.read"]
	users: {
		icepuma: roles: ["contributor"]
		randax: roles:  ["contributor"]
	}
}

// Images from before Tartan moved to its own repository. No build here makes them any more. With
// a rule only the newest of each stays: a commit's tag no longer keeps an older one. For now this
// only changes the report of the registry's clean-up. `cloud-commands` and `cloud-backups` get no
// rule, because the cluster names the first by digest.
registry: images: {
	"tartan": tag:               "latest"
	"tartan-release/forge": tag: "latest"
	"tartan-release/tt": tag:    "latest"
}
