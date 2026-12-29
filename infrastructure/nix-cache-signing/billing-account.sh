#!/usr/bin/env bash
# The billing account that pays for the project: the only open one, or $BILLING_ACCOUNT.
set -euo pipefail

if [[ -n "${BILLING_ACCOUNT:-}" ]]; then
	echo "$BILLING_ACCOUNT"
	exit
fi
accounts=$(gcloud billing accounts list --filter="open=true" --format="value(name.basename())")
if [[ -z "$accounts" || "$accounts" == *$'\n'* ]]; then
	echo "expected one open billing account, found: ${accounts:-none}" >&2
	echo "set BILLING_ACCOUNT to the one that pays" >&2
	exit 1
fi
echo "$accounts"
