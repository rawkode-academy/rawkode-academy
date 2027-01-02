package cuenv

import (
	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/infrastructure/identities"
)

schema.#Project

name:        "infrastructure-dns"
displayName: "DNS"

// Maintained by Tartan: secrets come from Infisical, not 1Password.
_ownEnvironment:     true
_ownCloudflareToken: true

// DNS is outside the Bun workspace and no task or plan uses Bun, so its jobs
// skip the workspace's `bun install` and never run its packages' install
// scripts beside the Cloudflare tokens.
_ciSkipBunWorkspace: true

// Pinned by commit and NAR hash matching
// projects/rawkode.tools/observability-collector/env.cue so CUE 0.18, Node, curl,
// and jq are available regardless of flake.nix.
let _nixpkgs = "github:NixOS/nixpkgs/5845f98838c97f955775009bea141c8e442b692c?narHash=sha256-9VCZAHS3oQT7vzDKhjNkBHUmtvBx/83xRaDsR0+qYyc="

let _t = tasks

let _infraInputs = [
	"env.cue",
	"infrastructure.cue",
	"dern.cue",
	"domains/**",
	"zone/**",
	schema.#ModuleFiles & {
		paths: [
			"cue.mod/**",
			"infrastructure/deploys/with-tartan-infisical.sh",
			"infrastructure/identities/identities.cue",
		]
	},
]

// Re-declare context-scoped Cloudflare tokens because _ownCloudflareToken skips
// the root env.cue block (which would otherwise pull a 1Password reference for
// workload runs).
contexts: {
	plan:  schema.#When & {infrastructure: "plan"}
	apply: schema.#When & {infrastructure: "apply|import|destroy|state-remove"}
}

env: {
	CLOUDFLARE_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce"

	context: {
		plan: CLOUDFLARE_API_TOKEN:  _readOnly & {secretName: "CLOUDFLARE_API_TOKEN"}
		apply: CLOUDFLARE_API_TOKEN: _readWrite & {secretName: "CLOUDFLARE_ROOT_TOKEN"}
	}
}

ci: pipelines: {
	// Every relevant pull, including forks. This pipeline uses only the
	// Digital Asset Links test. It has no infrastructure environment or OIDC
	// label and cannot select a plan or apply task.
	check: {
		providers: ["tartan"]
		when: {
			// Tartan only adds pull refs to an explicit branch or tag.
			// With manual alone the resolved push ref list would be empty.
			branch:      ["main"]
			pullRequest: true
			manual:      true
			// Every task in full, every night: a push runs only what its files changed.
			scheduled: "17 1 * * *"
		}
		tasks: [_t.checkAssociations]
	}

	// Read-only plan on trusted branches. Tartan's trust tier blocks untrusted
	// contributors and fork pull requests from entering `infrastructure-plan`
	// or minting an OIDC token; unrelated pushes skip via _infraInputs.
	"infrastructure-plan": {
		providers:   ["tartan"]
		environment: "infrastructure-plan"
		when: {
			branch: ["**"]
			manual: true
		}
		tasks: [_t."infrastructure-plan"]
	}

	// Approval-gated by tartan.cue (environments.infrastructure has approval: true
	// and branches: ["main"]). Unrelated pushes skip via _infraInputs.
	"infrastructure-apply": {
		providers:   ["tartan"]
		environment: "infrastructure"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t."infrastructure-apply"]
	}
}

tasks: {
	// Retained because dern.test.mjs compares checkAssociations against it.
	dernTest: schema.#Task & {
		description: "Test the Dern Digital Asset Links Worker and its certificate pin"
		command:     "nix"
		args:        ["shell", _nixpkgs + "#cue", _nixpkgs + "#nodejs", "-c", "node", "--test", "dern.test.mjs"]
		inputs:      ["dern.cue", "dern.test.mjs", "env.cue", "infrastructure.cue", "domains/**", "zone/**"]
		// `cue export` reads the whole module and fetches its dependencies.
		hermetic: false
	}

	checkAssociations: schema.#Task & {
		description: _t.dernTest.description
		command:     _t.dernTest.command
		args:        _t.dernTest.args
		hermetic:    false
		inputs: ["**", schema.#ModuleFiles & {
			paths: [
				"env.cue",
				"infrastructure/env.cue",
				"cue.mod/**",
				"cuenv.lock",
				"flake.nix",
				"flake.lock",
				"flakes/**",
			]
		}]
	}

	// Exchanges the Tartan workload identity for an Infisical-audience JWT
	// using the read-only identity, unsets CUENV_ENVIRONMENT so state resolves
	// to the un-env'd stack key, and runs init + plan from the repository root.
	"infrastructure-plan": schema.#Task & {
		hermetic: false
		command:  "nix"
		args: [
			"shell",
			_nixpkgs + "#curl",
			_nixpkgs + "#jq",
			"-c",
			"sh",
			"../../infrastructure/deploys/with-tartan-infisical.sh",
			identities.#TartanReadOnlyIdentityId,
			"--",
			"sh",
			"-eu",
			"-c",
			"""
				unset CUENV_ENVIRONMENT
				cd "$(git rev-parse --show-toplevel)"
				cuenv infra init --path infrastructure/dns
				cuenv infrastructure plan --path infrastructure/dns
				""",
		]
		env: {
			TARTAN_ID_TOKEN_URL:    schema.#EnvPassthrough
			TARTAN_ID_TOKEN_SECRET: schema.#EnvPassthrough
		}
		inputs: _infraInputs
	}

	// Exchanges the Tartan workload identity for an Infisical-audience JWT,
	// unsets CUENV_ENVIRONMENT so state resolves to the un-env'd stack key,
	// and runs init + apply from the repository root.
	"infrastructure-apply": schema.#Task & {
		hermetic: false
		command:  "nix"
		args: [
			"shell",
			_nixpkgs + "#curl",
			_nixpkgs + "#jq",
			"-c",
			"sh",
			"../../infrastructure/deploys/with-tartan-infisical.sh",
			identities.#TartanReadWriteIdentityId,
			"--",
			"sh",
			"-eu",
			"-c",
			"""
				unset CUENV_ENVIRONMENT
				cd "$(git rev-parse --show-toplevel)"
				cuenv infra init --path infrastructure/dns
				cuenv infrastructure apply --yes --path infrastructure/dns
				""",
		]
		env: {
			TARTAN_ID_TOKEN_URL:    schema.#EnvPassthrough
			TARTAN_ID_TOKEN_SECRET: schema.#EnvPassthrough
		}
		inputs: _infraInputs
	}
}
