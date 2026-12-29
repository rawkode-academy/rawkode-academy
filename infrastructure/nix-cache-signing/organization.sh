#!/usr/bin/env bash
# The Google organization a new project belongs to: the only one, or $ORGANIZATION. Empty without
# any, as for a personal account.
set -euo pipefail

if [[ -n "${ORGANIZATION:-}" ]]; then
	echo "$ORGANIZATION"
	exit
fi
organizations=$(gcloud organizations list --format="value(name.basename())")
if [[ "$organizations" == *$'\n'* ]]; then
	echo "expected at most one organization, found: $organizations" >&2
	echo "set ORGANIZATION to the one that owns the project" >&2
	exit 1
fi
echo "$organizations"
