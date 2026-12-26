// Package environments is the settings schema of Environments
// (`environments.tartan.rawkode.academy`).
//
// A cuenv pipeline that names an `environment` starts only if these settings let it. They are read
// from the default branch, so install it on the repository and not on a project:
//
//	extensions: "environments.tartan.rawkode.academy": environments.#Extension & {
//		settings: environments: production: hosts: ["api.cloudflare.com"]
//	}
package environments

// An installation of Environments on a repository.
#Extension: {
	id:       "environments.tartan.rawkode.academy"
	version:  "0.3.0"
	settings: #Settings
}

// Environments' settings.
#Settings: {
	// The environments, by the name pipelines use.
	environments: [#Name]: #Environment
}

#Name: =~"^[a-z0-9][a-z0-9-]{0,62}$"

// A branch, or the start of some followed by "*".
#Branches: =~"^[^*:\\s]+[*]?$" | "*"

// Who may run in an environment, and what they reach from it.
#Environment: {
	// The branches whose runs may use it, only "main" unless named. An entry is a branch, or the
	// start of some followed by "*": "release/*", or "*" for every branch.
	branches?: [...#Branches]
	// Whether a person has to approve each run first. False unless set.
	approval?: bool
	// The hosts its runs may reach besides those every run may: full domain names in lower case, or
	// "*." and one.
	hosts?: [...=~"^([*][.])?([a-z0-9]([a-z0-9-]*[a-z0-9])?[.])+[a-z][a-z0-9-]*[a-z0-9]$"]
	// Tags in the repository's registry, by name, that always point at the last release: once a run
	// of the pipeline passed on the default branch, Tartan moves the tag to the image that run made.
	// Nobody else can tag that image from then on.
	tags?: [#Tag]: #ReleaseTag
}

// A tag's name. A commit's full hash can't be one.
#Tag: =~"^[A-Za-z0-9_][A-Za-z0-9._-]{0,127}$" & !~"^([0-9a-fA-F]{40}|[0-9a-fA-F]{64})$"

// What a release tag follows.
#ReleaseTag: {
	// The cuenv project and its pipeline. Other pipelines in the environment move nothing.
	project!:  string & !=""
	pipeline!: string & !=""
	// The image, by its name after the repository's path: "deploy/settings", or "" for the
	// repository's own. Its annotation `academy.rawkode.tartan.images` has to list the images of
	// this repository that it uses, as "name@sha256:…" separated by commas. The tag moves only once
	// the repository has all of them.
	image!: =~"^([a-z0-9]+([._-]+[a-z0-9]+)*(/[a-z0-9]+([._-]+[a-z0-9]+)*)*)?$" & !~"^ci(/|$)"
}
