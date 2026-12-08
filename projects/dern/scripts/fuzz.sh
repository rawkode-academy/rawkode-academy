#!/usr/bin/env bash
# Runs every cargo-fuzz target.
#
# By default, runs with the stable toolchain from the Nix shell:
# RUSTC_BOOTSTRAP=1 unlocks the -Z flags cargo-fuzz passes, and the sanitizer
# is `none` because stable rustc ships no sanitizer runtimes (Dern forbids
# unsafe code, so coverage-guided fuzzing still catches panics and invariant
# failures).
#
# With `--asan` or `--ubsan` (requires a nightly rustup toolchain with sanitizer
# runtimes), runs `cargo +nightly fuzz run --sanitizer address` (and enables
# `-fsanitize=undefined` in CFLAGS/CGO_CFLAGS for C/Go FFI targets under `--ubsan`).
#
# Usage:
#   scripts/fuzz.sh [seconds per target] [target...]
#   scripts/fuzz.sh --asan [seconds per target] [target...]
#   scripts/fuzz.sh --ubsan [seconds per target] [target...]
#   FUZZ_SANITIZER=address FUZZ_TOOLCHAIN=+nightly scripts/fuzz.sh 60 bundle
set -euo pipefail
cd "$(dirname "$0")/../fuzz"

SANITIZER=${FUZZ_SANITIZER:-none}
TOOLCHAIN=${FUZZ_TOOLCHAIN:-}
ENABLE_FFI_UBSAN=${FUZZ_UBSAN:-0}

while [ $# -gt 0 ]; do
  case "$1" in
    --asan)
      SANITIZER=address
      TOOLCHAIN=${TOOLCHAIN:-+nightly}
      shift
      ;;
    --ubsan)
      SANITIZER=address
      TOOLCHAIN=${TOOLCHAIN:-+nightly}
      ENABLE_FFI_UBSAN=1
      shift
      ;;
    --sanitizer)
      SANITIZER=$2
      shift 2
      ;;
    --sanitizer=*)
      SANITIZER=${1#*=}
      shift
      ;;
    --nightly)
      TOOLCHAIN=+nightly
      shift
      ;;
    *)
      break
      ;;
  esac
done

SECONDS_PER_TARGET=${1:-120}
shift || true
TARGETS=("$@")
if [ ${#TARGETS[@]} -eq 0 ]; then
  TARGETS=(parsers pairing bundle view items cert store atproto)
fi

if [ -n "$TOOLCHAIN" ]; then
  unset RUSTC_BOOTSTRAP || true
else
  export RUSTC_BOOTSTRAP=1
fi

if [ "$ENABLE_FFI_UBSAN" = "1" ]; then
  export CFLAGS="${CFLAGS:-} -fsanitize=undefined -fno-sanitize-recover=all"
  export CGO_CFLAGS="${CGO_CFLAGS:-} -fsanitize=undefined -fno-sanitize-recover=all"
  export CGO_LDFLAGS="${CGO_LDFLAGS:-} -fsanitize=undefined"
fi

for target in "${TARGETS[@]}"; do
  echo "== fuzz $target for ${SECONDS_PER_TARGET}s (sanitizer=$SANITIZER${TOOLCHAIN:+, toolchain=$TOOLCHAIN})"
  if [ -n "$TOOLCHAIN" ]; then
    cargo "$TOOLCHAIN" fuzz run --sanitizer "$SANITIZER" "$target" -- -max_total_time="$SECONDS_PER_TARGET"
  else
    cargo fuzz run --sanitizer "$SANITIZER" "$target" -- -max_total_time="$SECONDS_PER_TARGET"
  fi
done
