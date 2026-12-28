package cuenv

import (
	"strings"

	"github.com/cuenv/cuenv/schema"
)

// Run by hand, with your own GitHub login (`gh auth login`, repo scope) and 1Password credentials.
_ownEnvironment:     true
_ownCloudflareToken: true

// Without "destroy": that archives a repository, or deletes one that no apply has touched yet.
let _infrastructure = [{allowInfrastructure: ["plan", "apply", "import"]}]

schema.#Project & {
	name:        "infrastructure-github-copies"
	displayName: "GitHub copies"

	env: {
		GITHUB_TOKEN: {
			value:    schema.#ExecSecret & {command: "gh", args: ["auth", "token"]}
			policies: _infrastructure
		}
		// Without a token the provider asks `gh` for one itself, so a destroy would still sign in.
		// This names a program that doesn't exist, and providerEnvironment in infrastructure.cue
		// hides every other login.
		GH_PATH: {
			value:    "/nonexistent/gh"
			policies: [{allowInfrastructure: ["plan", "apply", "import", "destroy"]}]
		}
	}

	tasks: {
		// Records the repositories in the state, which changes nothing on GitHub. Run it once,
		// before the first apply. Running it again skips those already recorded.
		adopt: schema.#Task & {
			hermetic: false
			script: """
				#!/usr/bin/env bash
				set -euo pipefail
				recorded=$(cuenv i state list)
				while read -r key name; do
					if grep -qw "github_repository.$key" <<<"$recorded"; then
						echo "$key is recorded already"
					else
						cuenv i import "github_repository.$key" "$name" </dev/null
					fi
				done <<'COPIES'
				\(strings.Join([for key, copy in _copies {"\(key) \(copy.name)"}], "\n"))
				COPIES
				"""
		}

		// The provider can't turn pull requests off
		// (integrations/terraform-provider-github#3198), so these tasks do it, for the same list
		// of repositories.
		pulls: {
			type: "group"

			// Fails while any copy still takes issues or pull requests.
			check: schema.#Task & {
				hermetic: false
				script: """
					#!/usr/bin/env bash
					set -euo pipefail
					open=0
					while read -r repo; do
						state=$(gh api "repos/$repo" --jq '"issues \\(.has_issues), pull requests \\(.has_pull_requests)"')
						echo "$repo: $state"
						[ "$state" = "issues false, pull requests false" ] || open=1
					done <<'COPIES'
					\(_repositories)
					COPIES
					exit "$open"
					"""
			}

			// Run it after the apply. To undo it for one repository:
			//   gh api --method PATCH repos/<owner>/<name> -F has_pull_requests=true
			disable: schema.#Task & {
				hermetic: false
				script: """
					#!/usr/bin/env bash
					set -euo pipefail
					while read -r repo; do
						gh api --method PATCH "repos/$repo" -F has_pull_requests=false --silent
						echo "$repo: pull requests are off"
					done <<'COPIES'
					\(_repositories)
					COPIES
					"""
			}
		}
	}
}

_repositories: strings.Join([for copy in _copies {"\(copy.owner)/\(copy.name)"}], "\n")
