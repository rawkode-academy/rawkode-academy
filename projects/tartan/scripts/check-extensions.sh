#!/usr/bin/env bash
# The SDK and each guest are independent workspaces with their own lockfiles.
set -euo pipefail
cd "$(dirname "$0")/.."

for manifest in sdk/rust/*/Cargo.toml extensions/*/Cargo.toml; do
	workspace="${manifest%/Cargo.toml}"
	echo "Checking $workspace"
	(
		cd "$workspace"
		cargo fmt --check
		cargo clippy --all-targets --locked -- -D warnings
		cargo test --locked
	)
done
