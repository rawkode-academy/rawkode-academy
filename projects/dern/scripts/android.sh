#!/usr/bin/env bash
# Builds the Android app: dern-mobile for arm64 with cargo-ndk, its Kotlin
# bindings with UniFFI, then a debug APK with Gradle.
#
# Needs the Android SDK (ANDROID_HOME) and NDK (ANDROID_NDK_HOME), a Rust
# target for aarch64-linux-android, cargo-ndk, JDK 17 and Gradle 8.14.
# The APK lands in android/app/build/outputs/apk/debug/app-debug.apk.
set -euo pipefail

cd "$(dirname "$0")/.."

target=aarch64-linux-android
bindings=android/app/build/generated/uniffi

cargo ndk -t arm64-v8a -P 28 -o android/app/src/main/jniLibs build -p dern-mobile --release

# Library mode reads the interface from the built library, so the bindings
# always match it. Read the unstripped copy in target/.
rm -rf "$bindings"
cargo run -p dern-mobile --features bindgen --bin uniffi-bindgen -- \
	generate --library "target/$target/release/libdern_mobile.so" \
	--language kotlin --no-format --out-dir "$bindings"

(cd android && "${GRADLE:-gradle}" --no-daemon assembleDebug)
ls -l android/app/build/outputs/apk/debug/app-debug.apk
