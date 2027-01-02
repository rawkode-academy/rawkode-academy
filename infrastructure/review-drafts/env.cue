package cuenv

import (
	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/infrastructure/identities"
)

schema.#Project

// The partner portal's private drafts bucket (projects/collab.rawkode.academy)
// and the two bucket-scoped tokens it signs URLs with. Kept apart from the
// portal so the portal's pull request jobs carry no Infisical identity.
name:        "infrastructure-review-drafts"
displayName: "Review Drafts"

// Managed by Tartan: secrets come from Infisical, not 1Password.
_ownEnvironment:     true
_ownCloudflareToken: true

let _t = tasks

let _infraInputs = [
	"env.cue",
	"infrastructure.cue",
	schema.#ModuleFiles & {
		paths: [
			"cue.mod/**",
			"infrastructure/deploys/with-tartan-infisical.sh",
			"infrastructure/identities/identities.cue",
		]
	},
]

// Pinned nixpkgs matching infrastructure/deploys/deploys.cue so curl and jq are
// available inside the infrastructure-plan and infrastructure-apply tasks.
let _nixpkgs = "github:NixOS/nixpkgs/5845f98838c97f955775009bea141c8e442b692c?narHash=sha256-9VCZAHS3oQT7vzDKhjNkBHUmtvBx/83xRaDsR0+qYyc="

let _infrastructure = [{allowInfrastructure: ["plan", "apply", "import", "destroy"]}]

// Re-declare context-scoped Cloudflare tokens because _ownCloudflareToken skips
// the root env.cue block (which would otherwise carry a 1Password reference for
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

	// cuenv withholds Infisical credentials from providers unless the project
	// passes them explicitly. The Infisical provider logs in with these; in
	// Tartan infrastructure plans and applies, infrastructure/deploys/with-tartan-infisical.sh
	// exchanges the job's workload identity and exports them before execing cuenv.
	INFISICAL_AUTH_JWT: {
		value:    schema.#ExecSecret & {command: "printenv", args: ["INFISICAL_AUTH_JWT"]}
		policies: _infrastructure
	}
	INFISICAL_MACHINE_IDENTITY_ID: {
		value:    schema.#ExecSecret & {command: "printenv", args: ["INFISICAL_MACHINE_IDENTITY_ID"]}
		policies: _infrastructure
	}
}

ci: pipelines: {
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
				cuenv infra init --path infrastructure/review-drafts
				cuenv infrastructure plan --path infrastructure/review-drafts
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
				cuenv infra init --path infrastructure/review-drafts
				cuenv infrastructure apply --yes --path infrastructure/review-drafts
				""",
		]
		env: {
			TARTAN_ID_TOKEN_URL:    schema.#EnvPassthrough
			TARTAN_ID_TOKEN_SECRET: schema.#EnvPassthrough
		}
		inputs: _infraInputs
	}
}
