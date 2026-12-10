package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
)

schema.#Project

name: "dern"

// Tools (Rust, Go, Node 24, jq, cargo-deny and cargo-fuzz) come from
// flake.nix, locally and in CI. Nothing here reads a secret.

let _t = tasks

let _rust = [
	"Cargo.toml",
	"Cargo.lock",
	"rustfmt.toml",
	"crates/**",
	"flake.nix",
	"flake.lock",
	"env.cue",
]

// Pull request jobs run code anyone with write access can change, so they get
// the same read-only token as the repository's pullRequest pipelines.
let _readOnly = {
	provider: github: permissions: {
		contents: "read"
		packages: "none"
		actions:  "none"
		issues:   "none"
	}
}

let _onPullRequestAndMain = {
	when: {
		pullRequest: true
		branch: ["main"]
		defaultBranch: true
		manual:        true
	}
}

ci: pipelines: {
	// The checks every change runs: formatting, lints, tests, the dependency
	// audit, the Quint models and the Nix package build.
	pullRequest: {
		when: pullRequest: true
		tasks: [_t.fmt, _t.clippy, _t.test, _t.deny, _t.quint, _t.build]
	}
	default: {
		when: {
			branch: ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t.fmt, _t.clippy, _t.test, _t.deny, _t.quint, _t.build]
	}

	// Slower layers get their own jobs so they run alongside the checks.
	devnet: _readOnly & _onPullRequestAndMain & {
		tasks: [_t.devnet]
	}
	fuzz: _readOnly & _onPullRequestAndMain & {
		tasks: [_t.fuzz]
	}

	// A new RustSec advisory against Cargo.lock fails without a code change.
	advisories: {
		when: {
			scheduled: "41 6 * * *"
			manual:    true
		}
		tasks: [_t.deny]
	}
}

tasks: [string]: hermetic: false

tasks: {
	fmt: schema.#Task & {
		description: "Check formatting"
		command:     "cargo"
		args: ["fmt", "--all", "--check"]
		inputs: _rust
	}

	clippy: schema.#Task & {
		description: "Lint every crate and target, denying warnings"
		command:     "cargo"
		args: ["clippy", "--workspace", "--all-targets", "--", "-D", "warnings"]
		inputs: _rust
	}

	test: schema.#Task & {
		description: "Run unit, scenario, property and known-answer tests"
		command:     "cargo"
		args: ["test", "--workspace"]
		inputs: _rust
	}

	deny: schema.#Task & {
		description: "Audit dependencies for advisories, sources and licences"
		command:     "cargo"
		args: ["deny", "check", "advisories", "sources", "licenses"]
		inputs: list.Concat([_rust, ["deny.toml"]])
	}

	quint: schema.#Task & {
		description: "Model-check the Quint specs"
		command:     "sh"
		args: ["-c", "npm install --prefix \"$TMPDIR/quint\" --no-audit --no-fund @informalsystems/quint@0.35.0 >/dev/null && PATH=\"$TMPDIR/quint/node_modules/.bin:$PATH\" scripts/quint.sh 10000"]
		inputs: ["specs/**", "scripts/quint.sh", "env.cue"]
	}

	// Builds the dern binary as a Nix package, with dern-cue-bridge's Go bridge built
	// in the sandbox.
	build: schema.#Task & {
		description: "Build the dern package with Nix"
		command:     "nix"
		args: ["build", "--no-link", "-L", ".#dern"]
		inputs: _rust
	}

	devnet: schema.#Task & {
		description: "Run the devnet integration tests, the CLI walkthrough and the OAuth check"
		command:     "bash"
		args: ["scripts/devnet.sh"]
		inputs: list.Concat([_rust, ["devnet/devnet.mjs", "devnet/package.json", "scripts/devnet.sh", "scripts/e2e.sh", "scripts/oauth-e2e.mjs"]])
	}

	fuzz: schema.#Task & {
		description: "Run every fuzz target for two minutes"
		command:     "bash"
		args: ["scripts/fuzz.sh", "120"]
		inputs: list.Concat([_rust, ["fuzz/**", "scripts/fuzz.sh"]])
	}
}
