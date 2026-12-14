#!/usr/bin/env bash
# Builds dern-mobile for Android and generates its Kotlin bindings for the
# shared :platform module in apps/android.
#
# Usage:
#   scripts/android.sh [--release] [--abis <abi>[,<abi>...]]
#
#   --release   Build the native libraries with the release profile (default: debug)
#   --abis      Android ABIs to build: arm64-v8a, armeabi-v7a, x86_64.
#               Defaults to DERN_ANDROID_ABIS, else arm64-v8a.
#
# Writes apps/android/platform/src/main/jniLibs/<abi>/libdern_mobile.so and the
# UniFFI bindings to apps/android/platform/build/generated/uniffi. Both are
# gitignored; without the bindings :platform compiles its stub sources.
# Needs cargo-ndk and an NDK (ANDROID_NDK_HOME, or the newest under the SDK).
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
platform_dir="$repo_root/apps/android/platform"
jni_root="$platform_dir/src/main/jniLibs"
bindings="$platform_dir/build/generated/uniffi"
target_dir="${CARGO_TARGET_DIR:-$repo_root/target}"
api=28

profile=debug
abis="${DERN_ANDROID_ABIS:-arm64-v8a}"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --release)
      profile=release
      shift
      ;;
    --abis)
      if [[ $# -lt 2 ]]; then
        echo "--abis needs a value" >&2
        exit 2
      fi
      abis="$2"
      shift 2
      ;;
    -h|--help)
      sed -n '2,15p' "$0"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 2
      ;;
  esac
done
abis="${abis// /,}"

if [[ -z "${ANDROID_NDK_HOME:-}" ]]; then
  sdk="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$HOME/Android/Sdk}}"
  ANDROID_NDK_HOME="$(ls -d "$sdk/ndk/"* 2>/dev/null | sort -V | tail -n 1 || true)"
  export ANDROID_NDK_HOME
fi
if [[ -z "${ANDROID_NDK_HOME:-}" ]]; then
  echo "ANDROID_NDK_HOME is not set and no NDK was found." >&2
  exit 1
fi

cargo_profile=()
if [[ "$profile" == "release" ]]; then
  cargo_profile=(--release)
fi

rm -rf "$jni_root" "$bindings"
mkdir -p "$jni_root" "$bindings"

first_target=""
IFS=',' read -r -a abi_list <<<"$abis"
for abi in "${abi_list[@]}"; do
  if [[ -z "$abi" ]]; then
    continue
  fi
  case "$abi" in
    arm64-v8a) rust_target="aarch64-linux-android" ;;
    armeabi-v7a) rust_target="armv7-linux-androideabi" ;;
    x86_64) rust_target="x86_64-linux-android" ;;
    *)
      echo "Unsupported ABI: $abi" >&2
      exit 1
      ;;
  esac
  if [[ -z "$first_target" ]]; then
    first_target="$rust_target"
  fi

  # The Nix dev shell carries a host AWS-LC for the dern package. Never let
  # aws-lc-sys link it into an Android library: build it from source instead.
  export "AWS_LC_SYS_USE_SYSTEM_${rust_target//-/_}=0"

  (
    cd "$repo_root"
    cargo ndk -t "$abi" -P "$api" -o "$jni_root" build -p dern-mobile "${cargo_profile[@]}"
  )
done

if [[ -z "$first_target" ]]; then
  echo "No ABI to build." >&2
  exit 2
fi

(
  cd "$repo_root"
  cargo run -p dern-mobile --features bindgen --bin uniffi-bindgen -- \
    generate --library "$target_dir/$first_target/$profile/libdern_mobile.so" \
    --language kotlin --no-format --out-dir "$bindings"
)

ls -lh "$jni_root"/*/libdern_mobile.so
