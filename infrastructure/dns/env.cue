package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

name:        "infrastructure-dns"
displayName: "DNS"

_ciInfisicalInfrastructure: true

// dern.test.mjs guards the Dern Digital Asset Links Worker and its pinned
// signing certificate, so every pull request that changes them runs it. CUE
// 0.18 (module.cue's language version) and Node come from a nixpkgs revision
// pinned by commit and NAR hash, because the repository shell has neither.
let _testNixpkgs = "github:NixOS/nixpkgs/5845f98838c97f955775009bea141c8e442b692c?narHash=sha256-9VCZAHS3oQT7vzDKhjNkBHUmtvBx/83xRaDsR0+qYyc="

let _t = tasks

ci: pipelines: pullRequest: {
	when: pullRequest: true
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
