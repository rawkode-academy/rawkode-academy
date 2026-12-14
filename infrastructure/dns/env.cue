package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

name:        "infrastructure-dns"
displayName: "DNS"

_ciInfisicalInfrastructure: true

// DNS is outside the Bun workspace and no task or plan uses Bun, so its jobs
// skip the workspace's `bun install` and never run its packages' install
// scripts beside the Cloudflare tokens.
_ciSkipBunWorkspace: true

// dern.test.mjs guards the Dern Digital Asset Links Worker and its pinned
// signing certificate, so every pull request that changes them runs it. CUE
// 0.18 (module.cue's language version) and Node come from a nixpkgs revision
// pinned by commit and NAR hash, because the repository shell has neither.
let _testNixpkgs = "github:NixOS/nixpkgs/5845f98838c97f955775009bea141c8e442b692c?narHash=sha256-9VCZAHS3oQT7vzDKhjNkBHUmtvBx/83xRaDsR0+qYyc="

let _t = tasks

// The test only reads the checkout, so the job's GITHUB_TOKEN can't write
// checks or pull requests either; cuenv's check run and summary comment are
// best effort and the job's own status reports the result.
ci: pipelines: pullRequest: {
	when: pullRequest: true
	provider: github: permissions: {
		checks:          "none"
		"pull-requests": "none"
	}
	tasks: [_t.dernTest]
}

tasks: dernTest: schema.#Task & {
	description: "Test the Dern Digital Asset Links Worker and its certificate pin"
	command:     "nix"
	args: ["shell", _testNixpkgs + "#cue", _testNixpkgs + "#nodejs", "-c", "node", "--test", "dern.test.mjs"]
	inputs: ["dern.cue", "dern.test.mjs", "env.cue", "infrastructure.cue", "domains/**", "zone/**"]
	// `cue export` reads the whole module and fetches its dependencies.
	hermetic: false
}
