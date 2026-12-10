#!/usr/bin/env bash
# Builds and verifies the Dern multi-platform Flutter app (Web, Android, iOS).
#
# Usage:
#   scripts/flutter.sh [subcommand] [options]
#
# Subcommands:
#   analyze                 Run `flutter pub get` and `flutter analyze --fatal-infos`
#   test                    Run `flutter test`
#   web                     Build production Web bundle (`--no-web-resources-cdn --csp`)
#   apk [--with-rust-android]
#                           Build Android APK (optionally bundling dern-mobile UniFFI)
#   aab [--with-rust-android]
#                           Build release Android App Bundle (.aab) for Google Play
#   ios [--with-rust-ios]   Build iOS Runner app (macOS; optionally bundling DernMobileFFI)
#   all                     Run analyze, test, and web (default)
#
# Android release signing reads DERN_KEYSTORE_PATH, DERN_KEYSTORE_PASSWORD,
# DERN_KEY_ALIAS and DERN_KEY_PASSWORD; DERN_REQUIRE_RELEASE_SIGNING=true fails
# the build without them. DERN_BUILD_NUMBER and DERN_BUILD_NAME set the
# versionCode and versionName.
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
flutter_dir="$repo_root/apps/flutter"

cmd="${1:-all}"
if [[ $# -gt 0 ]]; then
  shift
fi

with_rust_android=false
with_rust_ios=false
while [[ $# -gt 0 ]]; do
  case "$1" in
    --with-rust-android)
      with_rust_android=true
      shift
      ;;
    --with-rust-ios)
      with_rust_ios=true
      shift
      ;;
    -h|--help)
      sed -n '2,23p' "$0"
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
  local jni_root="$flutter_dir/android/app/src/main/jniLibs"
  local bindings="$flutter_dir/android/app/build/generated/uniffi"
  local api=28
  local abis="${DERN_ANDROID_ABIS:-arm64-v8a}"
  abis="${abis// /,}"
  export DERN_ANDROID_ABIS="$abis"

  if [[ -z "${ANDROID_NDK_HOME:-}" ]]; then
    local sdk="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$HOME/Android/Sdk}}"
    ANDROID_NDK_HOME="$(ls -d "$sdk/ndk/"* 2>/dev/null | sort -V | tail -n 1 || true)"
    export ANDROID_NDK_HOME
  fi
  if [[ -z "${ANDROID_NDK_HOME:-}" ]]; then
    echo "ANDROID_NDK_HOME is not set and no NDK was found." >&2
    exit 1
  fi

  local host_tag="linux-x86_64"
  local prebuilt_dir
  prebuilt_dir="$(ls -d "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/"* 2>/dev/null | head -n 1 || true)"
  if [[ -n "$prebuilt_dir" ]]; then
    host_tag="$(basename "$prebuilt_dir")"
  fi

  local cue_bridge
  cue_bridge="$(dirname "$(cd "$repo_root" && cargo metadata --format-version 1 |
    jq -r '.packages[] | select(.name == "dern-cue-bridge") | .manifest_path')")"

  rm -rf "$jni_root" "$bindings"
  mkdir -p "$jni_root" "$bindings"

  local first_target=""
  IFS=',' read -r -a abi_list <<<"$abis"
  for abi in "${abi_list[@]}"; do
    abi="${abi// /}"
    if [[ -z "$abi" ]]; then
      continue
    fi
    local rust_target goarch cc_prefix goarm=""
    case "$abi" in
      arm64-v8a)
        rust_target="aarch64-linux-android"
        goarch="arm64"
        cc_prefix="aarch64-linux-android"
        ;;
      armeabi-v7a)
        rust_target="armv7-linux-androideabi"
        goarch="arm"
        goarm="7"
        cc_prefix="armv7a-linux-androideabi"
        ;;
      x86_64)
        rust_target="x86_64-linux-android"
        goarch="amd64"
        cc_prefix="x86_64-linux-android"
        ;;
      *)
        echo "Unsupported ABI: $abi" >&2
        exit 1
        ;;
    esac
    if [[ -z "$first_target" ]]; then
      first_target="$rust_target"
    fi

    local jni="$jni_root/$abi"
    local bridge="$repo_root/target/cue-bridge-flutter-android/$abi"
    rm -rf "$bridge"
    mkdir -p "$bridge/release" "$jni"
    (
      cd "$cue_bridge"
      local env_args=(
        "CGO_ENABLED=1"
        "GOOS=android"
        "GOARCH=$goarch"
        "CC=$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$host_tag/bin/${cc_prefix}${api}-clang"
      )
      if [[ -n "$goarm" ]]; then
        env_args+=("GOARM=$goarm")
      fi
      env "${env_args[@]}" go build -trimpath -buildmode=c-shared \
        -ldflags="-s -w -extldflags '-Wl,-soname,libcue_bridge_android.so -Wl,-z,max-page-size=16384'" \
        -o "$bridge/libcue_bridge_android.so" bridge.go
    )
    printf '!<arch>\n' >"$bridge/release/libcue_bridge.a"
    cp "$bridge/libcue_bridge_android.h" "$bridge/release/libcue_bridge.h"
    cp "$bridge/libcue_bridge_android.so" "$jni/"

    (
      cd "$repo_root"
      CUE_BRIDGE_PATH="$bridge" DERN_CUE_BRIDGE_ANDROID="$bridge" \
        cargo ndk -t "$abi" -P "$api" -o "$jni_root" build -p dern-mobile --release
    )
  done

  (
    cd "$repo_root"
    cargo run -p dern-mobile --features bindgen --bin uniffi-bindgen -- \
      generate --library "target/$first_target/release/libdern_mobile.so" \
      --language kotlin --no-format --out-dir "$bindings"
  )
}

run_apk() {
  if [[ "$with_rust_android" == "true" ]]; then
    bundle_rust_android
    local abis="${DERN_ANDROID_ABIS:-arm64-v8a}"
    export DERN_ANDROID_ABIS="${abis// /,}"
  fi
  local mode_flag="--debug"
  local apk_name="app-debug.apk"
  if [[ "${DERN_BUILD_MODE:-debug}" == "release" ]]; then
    mode_flag="--release"
    apk_name="app-release.apk"
  fi
  (cd "$flutter_dir" && flutter pub get && flutter build apk "$mode_flag")
  local apk_path="$flutter_dir/build/app/outputs/flutter-apk/$apk_name"
  if [[ ! -f "$apk_path" ]]; then
    echo "Expected APK not found at $apk_path" >&2
    exit 1
  fi
  ls -lh "$apk_path"
}

# Adds --target-platform for the bundled ABIs and the build number and name.
append_flutter_android_args() {
  if [[ "$with_rust_android" == "true" ]]; then
    local platforms=()
    IFS=',' read -r -a abi_list <<<"${DERN_ANDROID_ABIS:-arm64-v8a}"
    for abi in "${abi_list[@]}"; do
      case "${abi// /}" in
        arm64-v8a) platforms+=("android-arm64") ;;
        armeabi-v7a) platforms+=("android-arm") ;;
        x86_64) platforms+=("android-x64") ;;
      esac
    done
    if [[ ${#platforms[@]} -gt 0 ]]; then
      flutter_args+=("--target-platform=$(IFS=','; echo "${platforms[*]}")")
    fi
  fi
  if [[ -n "${DERN_BUILD_NUMBER:-}" ]]; then
    flutter_args+=("--build-number=$DERN_BUILD_NUMBER")
  fi
  if [[ -n "${DERN_BUILD_NAME:-}" ]]; then
    flutter_args+=("--build-name=$DERN_BUILD_NAME")
  fi
}

run_aab() {
  if [[ "$with_rust_android" == "true" ]]; then
    export DERN_ANDROID_ABIS="${DERN_ANDROID_ABIS:-arm64-v8a,armeabi-v7a}"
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

run_ios() {
  if [[ "$(uname -s)" != "Darwin" ]]; then
    echo "iOS builds require macOS with Xcode." >&2
    exit 1
  fi
  if [[ "$with_rust_ios" == "true" ]]; then
    "$repo_root/scripts/ios.sh" --skip-xcodebuild
    rm -rf "$flutter_dir/ios/Generated" "$flutter_dir/ios/DernMobileFFI.xcframework"
    cp -R "$repo_root/ios/Generated" "$flutter_dir/ios/Generated"
    cp -R "$repo_root/ios/DernMobileFFI.xcframework" "$flutter_dir/ios/DernMobileFFI.xcframework"
  fi
  (cd "$flutter_dir" && flutter build ios --no-codesign)
}

case "$cmd" in
  analyze)
    run_analyze
    ;;
  test)
    run_test
    ;;
  web)
    run_web
    ;;
  apk)
    run_apk
    ;;
  aab)
    run_aab
    ;;
  ios)
    run_ios
    ;;
  all)
    run_analyze
    run_test
    run_web
    ;;
  *)
    echo "Unknown subcommand: $cmd" >&2
    exit 2
    ;;
esac
