package cuenv

import (
	"github.com/cuenv/cuenv/schema"
	c "github.com/cuenv/cuenv/contrib/contributors"
	xNix "github.com/cuenv/cuenv/contrib/nix"
)

let _removeDeterminateReceipt = """
	if [ -e /nix/receipt.json ]; then
	  if command -v sudo >/dev/null 2>&1; then
	    sudo rm -f /nix/receipt.json
	  else
	    rm -f /nix/receipt.json
	  fi
	fi
	"""

// Cache the Nix store on the Namespace runner's persistent volume and install
// Determinate Nix on top. Replaces the stock `c.#Nix` contributor so the cache,
// receipt cleanup and install steps stay in a single ordered group.
//
// These steps run first in every generated job, including jobs that later hold
// release secrets, so both third-party actions are pinned to full commit SHAs
// rather than mutable tags. Bump the SHA and the version comment together.
//
// The cached /nix volume is shared by every job on the runner profile, pull
// requests included, and Nix trusts store paths already on it without checking
// them again. A project whose release job must not build from that volume sets
// _ciNixCacheTasks to the tasks whose jobs may mount it; every other job then
// installs Nix on an empty store and fetches signed paths from the binary
// caches.
let _NamespaceNix = schema.#Contributor & {
	id: "namespaceNix"
	tasks: [
		{
			id:       "namespaceNix.cache"
			label:    "Cache /nix on Namespace volume"
			priority: 0
			if _ciNixCacheTasks != _|_ {
				ci: github: tasks: _ciNixCacheTasks
			}
			provider: github: {
				uses: "namespacelabs/nscloud-cache-action@1124a6f3ce44e5cf84cc22111530961f4d2a15f9" // v1.7.0
				with: cache: "nix"
			}
		},
		{
			id:       "namespaceNix.prepareReceipt"
			label:    "Prepare Determinate receipt"
			priority: 1
			dependsOn: ["namespaceNix.cache"]
			script: _removeDeterminateReceipt
		},
		{
			id:       "namespaceNix.install"
			label:    "Install Determinate Nix"
			priority: 2
			dependsOn: ["namespaceNix.prepareReceipt"]
			provider: github: {
				uses: "DeterminateSystems/determinate-nix-action@cd3e3d6d91e9e7ba9b416a3ad5e5ea1fbc2c072f" // v3.25.0
				with: "extra-conf": "accept-flake-config = true"
			}
		},
		{
			id:       "namespaceNix.cleanupReceipt"
			label:    "Prune Determinate Nix receipt"
			priority: 3
			dependsOn: ["namespaceNix.install"]
			script: _removeDeterminateReceipt
		},
	]
}

schema.#Base...

_ciNixCacheTasks?: [...string]

// A project may set _cuenvBinary to pin a different cuenv release for its own
// generated workflows; every other project keeps the repository-wide pin.
_cuenvBinary?: string

config: ci: cuenv: {
	source: "release"
	if _cuenvBinary == _|_ {
		version: "0.91.0"
	}
	if _cuenvBinary != _|_ {
		version: _cuenvBinary
	}
}

// Every project runs in a Nix dev shell. A project with its own flake.nix uses
// it; every other project, and the repository root, resolves to the root flake.
runtime: schema.#NixRuntime
hooks: onEnter: nix: xNix.#NixFlake

// A project may set _ciRequireReport to its repository-relative path. `cuenv
// ci` skips a project whose env.cue fails to evaluate and still exits 0, so the
// generated workflow then fails unless cuenv wrote that project's pipeline
// report (.cuenv/reports/<sha>/<absolute project path with / as ->.json).
_ciRequireReport?: string

// A project that reads #InfisicalSecret values in CI sets _ciInfisicalOidc and
// labels those tasks "infisical". Only their pipelines log in to Infisical with
// the job's GitHub OIDC token, so a deploy that doesn't read Infisical never
// holds it.
_ciInfisicalOidc?: true

// A project whose infrastructure workflows read #InfisicalSecret values sets
// _ciInfisicalInfrastructure, so its plan and apply jobs log in.
_ciInfisicalInfrastructure?: true

// Which Infisical identity a job logs in as. infrastructure/bootstrap writes
// the IDs as repository variables. Infrastructure applies use
// github-read-write, whose login also requires the `infrastructure` GitHub
// environment, so a job that skipped review is refused even if it asks for it.
// Infrastructure plans on pull requests use github-read-only, which reads
// credentials that can't change anything. Deploys on main use github-actions,
// which reads project secrets.
let _infisicalIdentity = "${{ endsWith(github.workflow, '-infrastructure-apply') && vars.INFISICAL_READ_WRITE_IDENTITY_ID || endsWith(github.workflow, '-infrastructure-plan') && vars.INFISICAL_READ_ONLY_IDENTITY_ID || vars.INFISICAL_MACHINE_IDENTITY_ID }}"
let _infisicalOidcTasks = (c.#InfisicalOidc & {#identityId: _infisicalIdentity}).tasks

// A project outside the Bun workspace sets _ciSkipBunWorkspace, so its jobs
// don't run `bun install` for the whole repository. cuenv still detects the
// root bun.lock for a project the workspace excludes, so without this flag
// every job would install the workspace's packages and run their install
// scripts, including jobs that hold release secrets.
_ciSkipBunWorkspace?: true

ci: providers: ["github"]

// Pull request jobs run code anyone with write access can change, so their
// GITHUB_TOKEN can read the repository and report checks, nothing more.
ci: pipelines: pullRequest?: provider: github: permissions: {
	contents: "read"
	packages: "none"
	actions:  "none"
	issues:   "none"
}
ci: contributors: [
	_NamespaceNix,
	if _ciSkipBunWorkspace == _|_ {
		c.#BunWorkspace
	},
	c.#CuenvRelease,
	c.#OnePassword,
	if _ciInfisicalOidc != _|_ {
		schema.#Contributor & {
			id: "infisical-oidc"
			when: taskLabels: ["infisical"]
			tasks: _infisicalOidcTasks
		}
	},
	if _ciInfisicalOidc != _|_ {
		schema.#Contributor & {
			id: "infisical"
			when: taskLabels: ["infisical"]
			tasks: c.#Infisical.tasks
		}
	},
	if _ciInfisicalInfrastructure != _|_ {
		schema.#Contributor & {
			id: "infisical-oidc"
			when: secretsProvider: ["infisical"]
			tasks: _infisicalOidcTasks
		}
	},
	if _ciInfisicalInfrastructure != _|_ {
		schema.#Contributor & {
			id: "infisical"
			when: secretsProvider: ["infisical"]
			tasks: c.#Infisical.tasks
		}
	},
	if _ciRequireReport != _|_ {
		schema.#Contributor & {
			id: "requireReport"
			tasks: [{
				id:       "requireReport.verify"
				label:    "Verify cuenv ran \(_ciRequireReport)"
				priority: 90
				script:   """
					suffix=$(printf '%s' '\(_ciRequireReport)' | tr '/' '-')
					if ! ls ".cuenv/reports/${GITHUB_SHA}/"*"-${suffix}.json" >/dev/null 2>&1; then
					  echo "::error::cuenv ci wrote no pipeline report for \(_ciRequireReport). It skipped the project (evaluation failed or timed out; look for 'Failed to evaluate env.cue' above) or found no affected tasks."
					  exit 1
					fi
					"""
			}]
		}
	},
]

ci: provider: github: {
	runner: "namespace-profile-linux-x86"
	runners: arch: {
		"linux-x64":    "namespace-profile-linux-x86"
		"darwin-arm64": "namespace-profile-darwin-arm64"
		amd64:          "namespace-profile-linux-x86"
	}
}

vcs: "cuenv-skills": {
	url:       "https://github.com/cuenv/cuenv.git"
	reference: "main"
	vendor:    false
	subdir:    ".agents/skills"
	path:      ".agents/skills/cuenv"
}

// A project that needs nothing from the repository's shared environment (the
// Cloudflare account, the Terraform workspace and the projects/ 1Password
// references) sets _ownEnvironment, so `-e production` resolves only what the
// project declares itself.
_ownEnvironment?: true

if _ownEnvironment == _|_ {
	env: environment: production: {
		CLOUDFLARE_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce"
		TF_WORKSPACE:          "production"
	}
}

_infisicalSecret: schema.#InfisicalSecret & {
	projectId:   "6575a392d7a5ef0555ade86b"
	environment: "production"
	apiUrl:      "https://app.infisical.com"
}

// What infrastructure/bootstrap writes to Infisical. An apply on main logs in
// as github-read-write and reads /infrastructure. A plan on a pull request
// logs in as github-read-only and reads /infrastructure/github-read-only,
// which holds nothing that can change Cloudflare or the state.
_readWrite: _infisicalSecret & {secretPath: "/infrastructure"}
_readOnly: _infisicalSecret & {secretPath: "/infrastructure/github-read-only"}

// A project that brings its own CLOUDFLARE_API_TOKEN, such as
// infrastructure/bootstrap, sets _ownCloudflareToken. Every other project gets
// one of three tokens, chosen by what the invocation is: the Workers token for
// tasks and shells, the read-only token for infrastructure plans, and the root
// token for infrastructure applies.
_ownCloudflareToken?: true

if _ownCloudflareToken == _|_ {
	contexts: {
		workload: schema.#When & {infrastructure: null}
		plan: schema.#When & {infrastructure: "plan"}
		// State commands that write need the read-write state key too.
		apply: schema.#When & {infrastructure: "apply|import|destroy|state-remove"}
	}

	env: context: {
		workload: environment: production: CLOUDFLARE_API_TOKEN: schema.#OnePasswordRef & {
			ref: "op://sa.rawkode.academy/cloudflare/api-tokens/workers"
		}
		plan: CLOUDFLARE_API_TOKEN: _readOnly & {secretName: "CLOUDFLARE_API_TOKEN"}
		apply: CLOUDFLARE_API_TOKEN: _readWrite & {secretName: "CLOUDFLARE_ROOT_TOKEN"}
	}
}

