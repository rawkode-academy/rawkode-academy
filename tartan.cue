package tartan

// Tartan's configuration for this repository: the Issues extension, with the repository's
// GitHub labels as a `labels` property so imported issues keep them. Every cuenv project gets
// the same Issues as its own (`projects`), so issues can be moved to the project they belong
// to. The repository is already a CUE module (cuenv), so this spells the installation out
// rather than importing tartan.rawkode.academy/issues.
let issues = extensions."issues.tartan.rawkode.academy"

extensions: "issues.tartan.rawkode.academy": {
	id:      "issues.tartan.rawkode.academy"
	version: "0.11.0"
	settings: properties: {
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

// Reviews follow branch tips. Delivery follows the Issues and Reviews installed here.
extensions: "reviews.tartan.rawkode.academy": {
	version: "0.1.0"
	settings: {}
}
extensions: "delivery.tartan.rawkode.academy": {
	version: "0.1.0"
	settings: {}
}

// Monorepo-wide architecture decision records, in MADR format.
extensions: "adr.tartan.rawkode.academy": {
	version: "0.1.0"
	settings: path: "docs/decisions"
}

// Cuenv Build shows every CI run of this repository's Tartan pipelines: queued, running,
// failed and passed, with each attempt and why it failed. Installed on every cuenv project
// too, so each project has Builds of its own; the repository's tab shows them all.
let build = extensions."cuenv-build.tartan.rawkode.academy"

extensions: "cuenv-build.tartan.rawkode.academy": {
	version: "0.2.0"
	settings: {}
}

projects: extensions: "cuenv-build.tartan.rawkode.academy": build

// Every branch and tag pushed to Tartan is pushed on to GitHub with a deploy key Tartan makes
// (shown under Mirrors in the repository's settings). Not forced: while pull requests still
// merge on GitHub, a branch GitHub has moved past is reported as diverged, never overwritten.
// Tartan's main also follows GitHub's: about every minute it fast-forwards to GitHub main, so
// merges on GitHub reach Tartan (and its CI) without a manual "Refresh main".
mirrors: github: {
	url:  "git@github.com:rawkode-academy/rawkode-academy.git"
	pull: "https://github.com/rawkode-academy/rawkode-academy.git"
}
