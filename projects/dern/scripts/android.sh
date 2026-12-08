#!/usr/bin/env bash
# Builds the Android app: dern-cue-bridge's Go bridge as a shared library,
# dern-mobile for arm64 with cargo-ndk, its Kotlin bindings with UniFFI,
# then a debug APK with Gradle.
#
# Needs the Android SDK (ANDROID_HOME) and NDK (ANDROID_NDK_HOME), Go 1.25,
# jq, a Rust target for aarch64-linux-android, cargo-ndk, JDK 17 and
# Gradle 8.14.
# The APK lands in android/app/build/outputs/apk/debug/app-debug.apk.
set -euo pipefail

cd "$(dirname "$0")/.."

target=aarch64-linux-android
api=28
bindings=android/app/build/generated/uniffi
jni=android/app/src/main/jniLibs/arm64-v8a

# Go has no static archives (c-archive) for Android, which is what dern-cue-bridge
# links, but it does build shared libraries (c-shared). Build the bridge as
# libcue_bridge_android.so, give dern-cue-bridge an empty archive with the bridge's
# header through CUE_BRIDGE_PATH, and let dern-mobile's build.rs link the
# shared library instead.
bridge="$PWD/target/cue-bridge-android"
cue_bridge=$(dirname "$(cargo metadata --format-version 1 |
	jq -r '.packages[] | select(.name == "dern-cue-bridge") | .manifest_path')")
rm -rf "$bridge"
mkdir -p "$bridge/release" "$jni"
(
	cd "$cue_bridge"
	CGO_ENABLED=1 GOOS=android GOARCH=arm64 \
		CC="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android$api-clang" \
		go build -trimpath -buildmode=c-shared \
		-ldflags="-s -w -extldflags '-Wl,-soname,libcue_bridge_android.so -Wl,-z,max-page-size=16384'" \
		-o "$bridge/libcue_bridge_android.so" bridge.go
)
printf '!<arch>\n' >"$bridge/release/libcue_bridge.a"
cp "$bridge/libcue_bridge_android.h" "$bridge/release/libcue_bridge.h"
cp "$bridge/libcue_bridge_android.so" "$jni/"

CUE_BRIDGE_PATH="$bridge" DERN_CUE_BRIDGE_ANDROID="$bridge" \
	cargo ndk -t arm64-v8a -P "$api" -o android/app/src/main/jniLibs build -p dern-mobile --release

# Library mode reads the interface from the built library, so the bindings
# always match it. Read the unstripped copy in target/.
rm -rf "$bindings"
cargo run -p dern-mobile --features bindgen --bin uniffi-bindgen -- \
	generate --library "target/$target/release/libdern_mobile.so" \
	--language kotlin --no-format --out-dir "$bindings"

(cd android && "${GRADLE:-gradle}" --no-daemon assembleDebug)
ls -l android/app/build/outputs/apk/debug/app-debug.apk
