#!/usr/bin/env bash
# Runs every cargo-fuzz target for a while. Uses the stable toolchain from the
# Nix shell: RUSTC_BOOTSTRAP unlocks the -Z flags cargo-fuzz passes, and the
# address sanitizer is off because stable rustc ships no sanitizer runtimes
# (Dern forbids unsafe code, so coverage-guided fuzzing still finds panics).
# Usage: scripts/fuzz.sh [seconds per target] [target...]
set -euo pipefail
cd "$(dirname "$0")/../fuzz"
SECONDS_PER_TARGET=${1:-120}
shift || true
TARGETS=("$@")
if [ ${#TARGETS[@]} -eq 0 ]; then
  TARGETS=(parsers pairing bundle view items)
fi
export RUSTC_BOOTSTRAP=1
for target in "${TARGETS[@]}"; do
  echo "== fuzz $target for ${SECONDS_PER_TARGET}s"
  cargo fuzz run --sanitizer none "$target" -- -max_total_time="$SECONDS_PER_TARGET"
done
