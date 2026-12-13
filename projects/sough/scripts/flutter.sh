#!/usr/bin/env bash
# Builds and verifies the Sough Flutter app (Web, unit/widget tests, and Android APK).
#
# Usage:
#   scripts/flutter.sh [subcommand] [options]
#
# Subcommands:
#   analyze                 Run `flutter pub get` and `flutter analyze --fatal-infos`
#   test                    Run `flutter test`
#   web                     Build production Web bundle (`--no-web-resources-cdn --csp`)
#   apk [--with-rust-android]
#                           Build Android APK (optionally bundling sough-mobile UniFFI)
#   aab [--with-rust-android]
#                           Build release Android App Bundle (.aab)
#   all                     Run analyze, test, and web (default)
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
flutter_dir="$repo_root/apps/flutter"

cmd="${1:-all}"
if [[ $# -gt 0 ]]; then
  shift
fi

with_rust_android=false
while [[ $# -gt 0 ]]; do
  case "$1" in
    --with-rust-android)
      with_rust_android=true
      shift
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

run_analyze() {
  (cd "$flutter_dir" && flutter pub get && flutter analyze --fatal-infos)
}

run_test() {
  (cd "$flutter_dir" && flutter test)
}

run_web() {
  (cd "$flutter_dir" && flutter build web --release --no-web-resources-cdn --csp)
  ls -lh "$flutter_dir/build/web/index.html" "$flutter_dir/build/web/flutter_bootstrap.js"
}

bundle_rust_android() {
  local cargo_bin="${CARGO_HOME:-$HOME/.cargo}/bin"
  if [[ -d "$cargo_bin" ]]; then
    export PATH="$PATH:$cargo_bin"
  fi

  local jni_root="$flutter_dir/android/app/src/main/jniLibs"
  local bindings="$flutter_dir/android/app/build/generated/uniffi"
  local api=28
  local abis="${SOUGH_ANDROID_ABIS:-arm64-v8a}"
  abis="${abis// /,}"
  export SOUGH_ANDROID_ABIS="$abis"

  if [[ -z "${ANDROID_NDK_HOME:-}" ]]; then
    local sdk="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$HOME/Android/Sdk}}"
    ANDROID_NDK_HOME="$(ls -d "$sdk/ndk/"* 2>/dev/null | sort -V | tail -n 1 || true)"
    export ANDROID_NDK_HOME
  fi
  if [[ -z "${ANDROID_NDK_HOME:-}" ]]; then
    echo "ANDROID_NDK_HOME is not set and no NDK was found." >&2
    exit 1
  fi

  rm -rf "$jni_root" "$bindings"
  mkdir -p "$jni_root" "$bindings"

  local first_target=""
  IFS=',' read -r -a abi_list <<<"$abis"
  for abi in "${abi_list[@]}"; do
    abi="${abi// /}"
    if [[ -z "$abi" ]]; then
      continue
    fi
    local rust_target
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

    (
      cd "$repo_root"
      cargo ndk -t "$abi" -P "$api" -o "$jni_root" build -p sough-mobile --release
    )
    find "$jni_root/$abi" -maxdepth 1 -type f -name '*.so' ! -name 'libsough_mobile.so' -delete
  done

  (
    cd "$repo_root"
    cargo run -p sough-mobile --features bindgen --bin uniffi-bindgen -- \
      generate --library "target/$first_target/release/libsough_mobile.so" \
      --language kotlin --no-format --out-dir "$bindings"
  )
}

append_flutter_android_args() {
  if [[ -n "${SOUGH_NOTEBOOK_PROJECT:-}" ]]; then
    flutter_args+=("--dart-define=SOUGH_NOTEBOOK_PROJECT=$SOUGH_NOTEBOOK_PROJECT")
  fi
  if [[ "$with_rust_android" == "true" ]]; then
    local abis="${SOUGH_ANDROID_ABIS:-arm64-v8a}"
    export SOUGH_ANDROID_ABIS="${abis// /,}"
    local platforms=()
    IFS=',' read -r -a abi_list <<<"$SOUGH_ANDROID_ABIS"
    for abi in "${abi_list[@]}"; do
      case "${abi// /}" in
        arm64-v8a) platforms+=("android-arm64") ;;
        armeabi-v7a) platforms+=("android-arm") ;;
        x86_64) platforms+=("android-x64") ;;
      esac
    done
    if [[ ${#platforms[@]} -gt 0 ]]; then
      local joined_platforms
      joined_platforms="$(IFS=','; echo "${platforms[*]}")"
      flutter_args+=("--target-platform=$joined_platforms")
    fi
  fi
  if [[ -n "${SOUGH_BUILD_NUMBER:-}" ]]; then
    flutter_args+=("--build-number=$SOUGH_BUILD_NUMBER")
  fi
  if [[ -n "${SOUGH_BUILD_NAME:-}" ]]; then
    flutter_args+=("--build-name=$SOUGH_BUILD_NAME")
  fi
}

run_apk() {
  local mode_flag="--debug"
  local apk_name="app-debug.apk"
  if [[ "${SOUGH_BUILD_MODE:-debug}" == "release" ]]; then
    mode_flag="--release"
    apk_name="app-release.apk"
  fi
  flutter_args=("$mode_flag")
  if [[ "$with_rust_android" == "true" ]]; then
    bundle_rust_android
  fi
  append_flutter_android_args
  (cd "$flutter_dir" && flutter pub get && flutter build apk "${flutter_args[@]}")
  local apk_path="$flutter_dir/build/app/outputs/flutter-apk/$apk_name"
  if [[ ! -f "$apk_path" ]]; then
    echo "Expected APK not found at $apk_path" >&2
    exit 1
  fi
  ls -lh "$apk_path"
}

run_aab() {
  if [[ "$with_rust_android" == "true" ]]; then
    export SOUGH_ANDROID_ABIS="${SOUGH_ANDROID_ABIS:-arm64-v8a,armeabi-v7a}"
    bundle_rust_android
  fi
  flutter_args=("--release")
  append_flutter_android_args
  (cd "$flutter_dir" && flutter pub get && flutter build appbundle "${flutter_args[@]}")
  local aab_path="$flutter_dir/build/app/outputs/bundle/release/app-release.aab"
  if [[ ! -f "$aab_path" ]]; then
    echo "Expected AAB not found at $aab_path" >&2
    exit 1
  fi
  ls -lh "$aab_path"
}

case "$cmd" in
  analyze) run_analyze ;;
  test) run_test ;;
  web) run_web ;;
  apk) run_apk ;;
  aab) run_aab ;;
  all)
    run_analyze
    run_test
    run_web
    ;;
  *)
    echo "Unknown subcommand: $cmd" >&2
    sed -n '2,17p' "$0" >&2
    exit 2
    ;;
esac
