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
	version:  "0.2.0"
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
}
