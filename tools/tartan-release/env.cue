package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

// Tartan's own release, built on Tartan. Today .github/workflows/tartan-container.yml makes the
// live one. This only rehearses it: see README.md for what is still missing before a switch.
name:                "tartan-release"
displayName:         "Tartan release"
_ownEnvironment:     true
_ownCloudflareToken: true
_ciSkipBunWorkspace: true

let _t = tasks

// It publishes nothing that anybody uses, and has no environment and no secret. Its branch runs it
// on every push. On main somebody starts it by hand.
ci: pipelines: rehearsal: {
	providers: ["tartan"]
	when: {
		branch: ["ci/tartan-release"]
		manual: true
	}
	// The last of a chain: each compiles Rust, and the machine has 8 GB. Listing the others here too
	// would run them again after a failure.
	tasks: [_t.gitops]
}

// The commit of the Academy monorepo whose infrastructure providers the forge's image knows. Move it
// when cuenv.lock gets another provider or version.
_monorepoCommit: "7cf10931db1ba6b5e33189602e01d7afda7f7ca5"

let _step = schema.#Task & {
	hermetic: false
	command:  "bash"
	// cuenv clears a task's environment. These are the job's login for its own quarantine in
	// Tartan's registry ("Images from CI" in Tartan's documentation).
	env: {
		DOCKER_CONFIG: cuenvPassthrough:          true
		TARTAN_CI_IMAGE_PREFIX: cuenvPassthrough: true
		TARTAN_CI_REVISION: cuenvPassthrough:     true
		TARTAN_MONOREPO_COMMIT: _monorepoCommit
	}
	inputs: ["**", schema.#ModuleFiles & {paths: ["projects/tartan/**"]}]
}

tasks: {
	modules: _step & {
		description: "Build every first-party module, publish them to a registry on this machine, and check what the forge asks for"
		args: ["release.sh", "modules"]
	}
	image: _step & {
		description: "Build the forge's image with the provider types, look inside it, and push it"
		args: ["release.sh", "image"]
		dependsOn: [_t.modules]
	}
	tt: _step & {
		description: "Build the tt command for Linux, and push it with its checksum"
		args: ["release.sh", "tt"]
		dependsOn: [_t.image]
	}
	gitops: _step & {
		description: "Pack the cluster's settings with the image's digest, and read them back"
		args: ["release.sh", "gitops"]
		dependsOn: [_t.tt]
	}
}
