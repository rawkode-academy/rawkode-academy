#!/usr/bin/env bash
# Builds dern-mobile for Android and generates its Kotlin bindings for the
# shared :platform module in apps/android.
#
# Usage:
#   scripts/android.sh [--release] [--abis <abi>[,<abi>...]]
#   scripts/android.sh --bindings-only
#
#   --release        Build the native libraries with the release profile (default: debug)
#   --abis           Android ABIs to build: arm64-v8a, armeabi-v7a, x86_64.
#                    Defaults to DERN_ANDROID_ABIS, else arm64-v8a.
#   --bindings-only  Build dern-mobile for this machine only and generate the
#                    bindings from it: no NDK, no jniLibs. Enough for the JVM
#                    and Robolectric unit tests, not for an APK.
#
# Writes apps/android/platform/src/main/jniLibs/<abi>/libdern_mobile.so and the
# UniFFI bindings to apps/android/platform/build/generated/uniffi. Both are
# gitignored; without the bindings :platform compiles its stub sources.
# Every run also builds the host library into $CARGO_TARGET_DIR/debug,
# which :core:data's Robolectric tests load through JNA to run against the
# real core, and the enrolled_keyring example those tests unlock offline.
# Needs cargo-ndk and an NDK (ANDROID_NDK_HOME, or the newest under the SDK),
# except with --bindings-only.
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
platform_dir="$repo_root/apps/android/platform"
jni_root="$platform_dir/src/main/jniLibs"
bindings="$platform_dir/build/generated/uniffi"
target_dir="${CARGO_TARGET_DIR:-$repo_root/target}"
api=28

profile=debug
abis="${DERN_ANDROID_ABIS:-arm64-v8a}"
bindings_only=false
while [[ $# -gt 0 ]]; do
  case "$1" in
    --bindings-only)
      bindings_only=true
      shift
      ;;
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
      sed -n '2,24p' "$0"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 2
      ;;
  esac
done
abis="${abis// /,}"

# Generates the Kotlin bindings from a built dern-mobile library.
generate_bindings() {
  (
    cd "$repo_root"
    cargo run -p dern-mobile --features bindgen --bin uniffi-bindgen -- \
      generate --library "$1" \
      --language kotlin --no-format --out-dir "$bindings"
  )
}

# Builds dern-mobile for this machine (debug) and prints the library's path.
# :core:data's real-core tests load it through JNA, and run the
# enrolled_keyring example to get a device that unlocks without a PDS.
build_host_library() {
  (
    cd "$repo_root"
    cargo build -p dern-mobile --features bindgen --lib >&2
    cargo build -p dern-mobile --example enrolled_keyring >&2
  )
  if [[ "$(uname -s)" == "Darwin" ]]; then
    echo "$target_dir/debug/libdern_mobile.dylib"
  else
    echo "$target_dir/debug/libdern_mobile.so"
  fi
}

if [[ "$bindings_only" == true ]]; then
  if [[ "$profile" == "release" ]]; then
    echo "--bindings-only builds the debug host library; drop --release" >&2
    exit 2
  fi
  # Stale Android libraries would not match the new bindings.
  rm -rf "$jni_root" "$bindings"
  mkdir -p "$bindings"
  host_library="$(build_host_library)"
  generate_bindings "$host_library"
  ls -lh "$host_library"
  exit 0
fi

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

  # 16 KB pages: link every library (dern-mobile and the other cdylibs
  # cargo-ndk copies, such as libturso_sdk_kit.so) with 16 KB LOAD segment
  # alignment. The NDK does this by default for arm64-v8a only, and
  # scripts/android-verify-bundle.sh refuses a release with any library below
  # it.
  rustflags_variable="CARGO_TARGET_$(tr '[:lower:]-' '[:upper:]_' <<<"$rust_target")_RUSTFLAGS"
  export "$rustflags_variable=${!rustflags_variable:+${!rustflags_variable} }-C link-arg=-Wl,-z,max-page-size=16384"

  (
    cd "$repo_root"
    cargo ndk -t "$abi" -P "$api" -o "$jni_root" build -p dern-mobile "${cargo_profile[@]}"
  )
done

if [[ -z "$first_target" ]]; then
  echo "No ABI to build." >&2
  exit 2
fi

generate_bindings "$target_dir/$first_target/$profile/libdern_mobile.so"
host_library="$(build_host_library)"

ls -lh "$jni_root"/*/libdern_mobile.so "$host_library"
