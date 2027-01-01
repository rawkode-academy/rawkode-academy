package cuenv

import "github.com/cuenv/cuenv/schema"

_ownEnvironment: true

// Run by hand with 1Password credentials, like infrastructure/bootstrap.
_ownCloudflareToken: true

// Keep the cloud workflow's identity selectors as well as the generated
// clients, dependency lock, patch inputs and toolchain used in the check.
let _checkInputs = [
	"**",
	schema.#ModuleFiles & {
		paths: [
			// Every glob must match. Keep the native check runnable after
			// the mirror workflow is retired.
			"{env.cue,.github/workflows/rawkode-cloud.yml}",
			"projects/rawkode.academy/identity/src/**",
			"projects/rawkode.academy/identity/migrations/**",
			"projects/rawkode.academy/identity/package.json",
			"projects/rawkode.dev/patches/**",
			"projects/env.cue", "cue.mod/**", "cuenv.lock",
			"package.json", "bun.lock", "flake.nix", "flake.lock", "flakes/**",
		]
	},
]

let _infraActions = [
	"plan",
	"apply",
	"import",
	"destroy",
	"state-list",
	"state-remove",
	"state-recover",
	"state-pull",
	"state-restore",
	"state-migrate",
	"state-rename",
	"unlock",
]

let _image = schema.#Task & {
	hermetic: false
	// The runner's login for the registry. cuenv clears a task's environment.
	env: {
		DOCKER_CONFIG: cuenvPassthrough:          true
		TARTAN_CI_IMAGE_PREFIX: cuenvPassthrough: true
		TARTAN_CI_REVISION: cuenvPassthrough:     true
	}
	command: "bash"
}

schema.#Project & {
	let _t = tasks

	name:        "rawkode-cloud"
	displayName: "Rawkode Cloud"
	group:       "Sites"

	env: {
		CLOUDFLARE_API_TOKEN: {
			value:    schema.#OnePasswordRef & {ref: "op://Employee/Cloudflare/api-tokens/all-access"}
			policies: [{allowInfrastructure: _infraActions}]
		}
		// A NetBird personal access token, for the network and setup key.
		NB_PAT: {
			value:    schema.#OnePasswordRef & {ref: "op://Employee/netbird-access-token/password"}
			policies: [{allowInfrastructure: _infraActions}]
		}
		INFISICAL_UNIVERSAL_AUTH_CLIENT_ID: {
			value:    schema.#OnePasswordRef & {ref: "op://Employee/Infisical/machine-identity/client-id"}
			policies: [{allowInfrastructure: _infraActions}]
		}
		INFISICAL_UNIVERSAL_AUTH_CLIENT_SECRET: {
			value:    schema.#OnePasswordRef & {ref: "op://Employee/Infisical/machine-identity/client-secret"}
			policies: [{allowInfrastructure: _infraActions}]
		}
	}

	ci: pipelines: validate: {
		providers: ["tartan"]
		when: {
			branch:      ["main"]
			pullRequest: true
			manual:      true
		}
		tasks: [_t.validate]
	}

	// By hand, on main, in Tartan's Builds tab. A run that passes puts the image at
	// code.rawkode.dev/rawkode-academy/monorepo/cloud-backups, tagged with the commit, and its log
	// ends with the digest for the jobs. Nothing deploys it. commands-image does the same for
	// cloud-commands, where OpenClaw runs commands.
	ci: pipelines: "backups-image": {
		providers:   ["tartan"]
		environment: "images"
		when: manual: true
		tasks: [_t."backups-image"]
	}
	ci: pipelines: "commands-image": {
		providers:   ["tartan"]
		environment: "images"
		when: manual: true
		tasks: [_t."commands-image"]
	}

	tasks: {
		validate: schema.#Task & {
			description: "Validate identity clients, GitOps kustomizations and local Warpgate"
			hermetic:    false
			command:     "bash"
			args:        ["scripts/ci.sh"]
			inputs:      _checkInputs
		}
		"backups-image": _image & {
			description: "Test and push the image of the backup jobs (Tartan CI only)"
			args:        ["scripts/publish-image.sh", "backups", "cloud-backups"]
			inputs:      ["scripts/publish-image.sh", "backups/**"]
		}
		"commands-image": _image & {
			description: "Test and push the image that OpenClaw's commands run in (Tartan CI only)"
			args:        ["scripts/publish-image.sh", "commands", "cloud-commands"]
			inputs:      ["scripts/publish-image.sh", "commands/**"]
		}
		cilium: schema.#Task & {
			description: "Render the Cilium manifest that Talos applies at bootstrap"
			hermetic:    false
			command:     "bash"
			args:        ["scripts/cilium.sh"]
			inputs:      ["scripts/cilium.sh", "manifests/cilium-values.yaml"]
		}
	}
}
