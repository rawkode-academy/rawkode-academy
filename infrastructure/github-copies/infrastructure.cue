package cuenv

import (
	"github.com/cuenv/cuenv/schema"
	"registry.terraform.io/integrations/github:github_provider"
	github_repository "registry.terraform.io/integrations/github/resources/github_repository"
)

// The GitHub copies of the repositories that live on Tartan (code.rawkode.dev). Work happens
// there, so the copies take no issues and no pull requests. Turning either back on brings the old
// ones back.
//
// Every other setting is the one the repository had on 28 December 2026, because the provider
// resets what isn't written down.
//
// rawkode/dern is left out: its issues are private, and stay on GitHub until they have a private
// place on Tartan.
//
// First time, from this directory:
//
//	cuenv sync infrastructure
//	cuenv task adopt
//	cuenv i apply
//	cuenv task close
//	cuenv task check
//
// Say yes to the apply only if it creates, replaces and deletes no repository.
//
// After an apply that failed or was interrupted, the next one can say "No changes" although a
// setting never reached GitHub. For each repository that wasn't done, run
// `cuenv i state remove github_repository.<key>`, then adopt and apply again.
// If cuenv itself was killed, its next run says what to do first.
//
// To take a repository out of the list, run that `state remove` first. Otherwise the next apply
// deletes or archives it. Never run `cuenv i destroy`.
//
// Dependabot can't open pull requests on these copies any more.

_account: "0aeb879de8e3cdde5fb3d413025222ce"

#Copy: {
	owner!: string
	name!:  string
	// Its settings on GitHub, besides issues and pull requests.
	settings: _defaults
}

// What most of the copies have.
_defaults: {
	visibility:                  "public" | "private" | *"public"
	has_wiki:                    bool | *true
	has_projects:                bool | *false
	has_discussions:             bool | *false
	is_template:                 false
	allow_merge_commit:          bool | *true
	allow_squash_merge:          true
	allow_rebase_merge:          true
	allow_auto_merge:            bool | *false
	allow_update_branch:         bool | *false
	delete_branch_on_merge:      bool | *false
	merge_commit_title:          string | *"MERGE_MESSAGE"
	merge_commit_message:        string | *"PR_TITLE"
	squash_merge_commit_title:   string | *"COMMIT_OR_PR_TITLE"
	squash_merge_commit_message: string | *"COMMIT_MESSAGES"
	web_commit_signoff_required: false
	...
}

_korora:  #Copy & {owner: "korora-tech"}
_rawkode: #Copy & {owner: "rawkode"}

_copies: [string]: #Copy
_copies: {
	antarctical: _korora & {
		name: "antarctical"
		settings: description: "A native Linux Google Calendar viewer with multiple accounts, calendar views, tray access, and desktop reminders."
	}
	chinstrap: _korora & {
		name: "chinstrap"
		settings: description: "A native Linux recording studio for screens, windows, cameras, and microphones, with on-device transcription."
	}
	eloquawk: _korora & {name: "eloquawk"}
	flipper: _korora & {
		name: "flipper"
		settings: description: "A Linux browser and profile picker that routes links using local rules."
	}
	rockhopper: _korora & {
		name: "rockhopper"
		settings: description: "A native Wayland launcher for apps, windows, commands, emoji, and encrypted clipboard history."
	}
	alteran: #Copy & {
		owner: "alteran-social"
		name:  "alteran"
		settings: {
			description:               "atproto PDS built around Cloudflare Workers"
			has_wiki:                  false
			allow_merge_commit:        false
			allow_auto_merge:          true
			allow_update_branch:       true
			delete_branch_on_merge:    true
			squash_merge_commit_title: "PR_TITLE"
		}
	}
	apsides: _rawkode & {
		name: "apsides"
		settings: {
			description:  "Compiled reactive GitOps for Kubernetes"
			has_wiki:     false
			has_projects: true
		}
	}
	kubectl_ditto: _rawkode & {
		name: "kubectl-ditto"
		settings: has_projects: true
	}
	rawkode: _rawkode & {
		name: "rawkode"
		settings: {
			description:                 "Rawkode's Modern Life"
			homepage_url:                "https://rawkode.dev"
			has_wiki:                    false
			allow_merge_commit:          false
			allow_auto_merge:            true
			delete_branch_on_merge:      true
			squash_merge_commit_title:   "PR_TITLE"
			squash_merge_commit_message: "PR_BODY"
		}
	}
	// Slog, under its first name.
	health: _rawkode & {
		name: "health"
		settings: {
			visibility:   "private"
			has_wiki:     false
			has_projects: true
		}
	}
	academy: #Copy & {
		owner: "rawkode-academy"
		name:  "rawkode-academy"
		settings: {
			description:                 "Rawkode Academy Monorepository"
			homepage_url:                "https://rawkode.academy"
			has_wiki:                    false
			has_projects:                true
			has_discussions:             true
			allow_merge_commit:          false
			allow_auto_merge:            true
			allow_update_branch:         true
			delete_branch_on_merge:      true
			merge_commit_title:          "PR_TITLE"
			merge_commit_message:        "PR_BODY"
			squash_merge_commit_title:   "PR_TITLE"
			squash_merge_commit_message: "PR_BODY"
		}
	}
}

infrastructure: {
	// By hand only: no plans on pull requests, no applies on main.
	state: s3: {
		bucket:          "cuenv-state"
		region:          "auto"
		endpoint:        "https://\(_account).r2.cloudflarestorage.com"
		accessKeyId:     schema.#OnePasswordRef & {ref: "op://sa.rawkode.academy/cuenv-state/username"}
		secretAccessKey: schema.#OnePasswordRef & {ref: "op://sa.rawkode.academy/cuenv-state/password"}
	}

	// The provider sees only what env.cue gives it, so no other GitHub login on the machine is used.
	providerEnvironment: "isolated"

	// One per owner. The token comes from GITHUB_TOKEN in env.cue.
	providers: {
		for copy in _copies {
			(copy.owner): github_provider.#Provider & {configuration: owner: copy.owner}
		}
	}

	resources: {
		for key, copy in _copies {
			(key): github_repository.#Resource & {
				provider: copy.owner
				configuration: copy.settings & {
					name:       copy.name
					has_issues: false
					// So that a destroy archives a repository rather than deleting it.
					archive_on_destroy: true
				}
			}
		}
	}
}
