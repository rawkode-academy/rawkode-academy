#!/usr/bin/env bash
# Never modify Flutter's generated sources or Play libraries.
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
rm -rf "$out/jniLibs" "$out/bindings"
mkdir -p "$out/jniLibs/$abi"
if [[ ${2:-debug} == release ]]; then
  [[ $abi == arm64-v8a ]]
  cargo ndk -t arm64-v8a -t armeabi-v7a -P 28 build --locked --release -p sough-mobile
  mkdir -p "$out/jniLibs/armeabi-v7a"
  cp "${CARGO_TARGET_DIR:-target}/armv7-linux-androideabi/release/libsough_mobile.so" "$out/jniLibs/armeabi-v7a/"
  lib="${CARGO_TARGET_DIR:-target}/$target/release/libsough_mobile.so"
else
  cargo ndk -t "$abi" -P 28 build --locked -p sough-mobile
  lib="${CARGO_TARGET_DIR:-target}/$target/debug/libsough_mobile.so"
fi
cp "$lib" "$out/jniLibs/$abi/"
cargo run --locked -p sough-mobile --features bindgen --bin uniffi-bindgen -- \
  generate --library "$lib" --language kotlin --no-format --out-dir "$out/bindings"
