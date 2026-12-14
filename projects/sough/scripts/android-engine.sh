#!/usr/bin/env bash
# Debug builds only. Keep Flutter's generated sources and Play libraries untouched.
set -euo pipefail
cd "$(dirname "$0")/.."
abi="${1:-arm64-v8a}"
case "$abi" in
  arm64-v8a) target=aarch64-linux-android ;;
  x86_64) target=x86_64-linux-android ;;
  *) echo "Expected arm64-v8a or x86_64" >&2; exit 2 ;;
esac
out=apps/android/build/engine
export CARGO_PROFILE_DEV_DEBUG=0
cargo ndk -t "$abi" -P 28 build --locked -p sough-mobile
lib="${CARGO_TARGET_DIR:-target}/$target/debug/libsough_mobile.so"
rm -rf "$out/jniLibs" "$out/bindings"
mkdir -p "$out/jniLibs/$abi"
cp "$lib" "$out/jniLibs/$abi/"
cargo run --locked -p sough-mobile --features bindgen --bin uniffi-bindgen -- \
  generate --library "$lib" --language kotlin --no-format --out-dir "$out/bindings"
