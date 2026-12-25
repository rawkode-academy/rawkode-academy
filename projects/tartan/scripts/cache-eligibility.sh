#!/usr/bin/env bash
# Inventory the static prerequisites for remote publication without running any tasks.
# Only policy fields reach stdout. Leave task arguments and environment out of reports.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
errors="$(mktemp)"
trap 'rm -f "$errors"' EXIT
packages() {
	git ls-files -z -- env.cue '**/env.cue' |
	while IFS= read -r -d '' file; do
		if (cd "$(dirname "$file")" && cue export .:cuenv -e tasks --out json) 2>"$errors"; then
			continue
		fi
		# Distinguish a package without tasks from an incomplete or invalid package.
		if grep -Eq '^(reference "tasks" not found:|cannot reference optional field: tasks:)$' "$errors"; then
			echo '{}'
		else
			echo "Could not evaluate tasks in $file" >&2
			return 1
		fi
	done
}

# Follow task groups and sequences once. A dependency embeds a copy of the referenced
# task, so counting a recursive walk through every JSON object would inflate the result.
packages | jq -c '
	def tasks:
		if type == "array" then .[] | tasks
		elif type != "object" then empty
		elif .cuenvRef.kind? == "task" then .
		elif .type? == "group" then
			del(.type, .description, .maxConcurrency, .cuenvRef, .dependsOn) | .[] | tasks
		else empty end;
	[.[] | tasks | {
		mode: (.cache.mode // "never"),
		sandbox: (if .hermetic == false then "none"
			elif (.hermetic | type) == "object" then .hermetic.sandbox // "dir"
			else "dir" end),
		network: (.hermetic == false or ((.hermetic.network?) // false))
	}]
' | jq -s '
	def writable: .mode == "write" or .mode == "read-write";
	def isolated: (.sandbox == "strict" or .sandbox == "auto") and .network == false;
	{
		packages: length,
		with_tasks: map(select(length > 0)) | length,
		tasks: flatten | length,
		modes: flatten | group_by(.mode) | map({mode: .[0].mode, count: length}),
		sandboxes: flatten | group_by(.sandbox) | map({sandbox: .[0].sandbox, count: length}),
		candidates: flatten | map(select(writable and isolated)) | length
	}
'
