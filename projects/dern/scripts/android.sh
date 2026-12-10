#!/usr/bin/env bash
# Builds the Android app: dern-cue-bridge's Go bridge as a shared library,
# dern-mobile with cargo-ndk, its Kotlin bindings with UniFFI, then the
# Gradle APK or release AAB.
#
# Default invocation keeps the CI invariant: builds only arm64-v8a and
# produces android/app/build/outputs/apk/debug/app-debug.apk.
#
# Flags:
#   --multi-abi     Build arm64-v8a, armeabi-v7a, and x86_64.
#   --release-aab   Build release Android App Bundle (defaults to all 3 ABIs).
#   --release-apk   Build release APK.
#   --debug-apk     Build debug APK (default).
set -euo pipefail

cd "$(dirname "$0")/.."

api=28
bindings=android/app/build/generated/uniffi
jni_root=android/app/src/main/jniLibs
gradle_task="assembleDebug"
abis="${DERN_ANDROID_ABIS:-}"

while [[ $# -gt 0 ]]; do
	case "$1" in
	--multi-abi)
		abis="${DERN_ANDROID_ABIS:-arm64-v8a armeabi-v7a x86_64}"
		shift
		;;
	--release-aab)
		gradle_task="bundleRelease"
		if [[ -z "$abis" ]]; then
			abis="arm64-v8a armeabi-v7a x86_64"
		fi
		shift
		;;
	--release-apk)
		gradle_task="assembleRelease"
		shift
		;;
	--debug-apk)
		gradle_task="assembleDebug"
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

if [[ -z "$abis" ]]; then
	abis="arm64-v8a"
fi

cue_bridge=$(dirname "$(cargo metadata --format-version 1 |
	jq -r '.packages[] | select(.name == "dern-cue-bridge") | .manifest_path')")

rm -rf "$jni_root"
mkdir -p "$jni_root"

first_rust_target=""
abi_csv=""

for abi in $abis; do
	case "$abi" in
	arm64-v8a)
		rust_target="aarch64-linux-android"
		goarch="arm64"
		goarm=""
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
		goarm=""
		cc_prefix="x86_64-linux-android"
		;;
	*)
		echo "Unsupported Android ABI: $abi" >&2
		exit 2
		;;
	esac

	if [[ -z "$first_rust_target" ]]; then
		first_rust_target="$rust_target"
	fi
	if [[ -z "$abi_csv" ]]; then
		abi_csv="$abi"
	else
		abi_csv="$abi_csv,$abi"
	fi

	jni="$jni_root/$abi"
	bridge="$PWD/target/cue-bridge-android/$abi"
	rm -rf "$bridge"
	mkdir -p "$bridge/release" "$jni"
	(
		cd "$cue_bridge"
		env_args=(
			"CGO_ENABLED=1"
			"GOOS=android"
			"GOARCH=$goarch"
			"CC=$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/${cc_prefix}${api}-clang"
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

	CUE_BRIDGE_PATH="$bridge" DERN_CUE_BRIDGE_ANDROID="$bridge" \
		cargo ndk -t "$abi" -P "$api" -o "$jni_root" build -p dern-mobile --release
done

# Library mode reads the interface from the built library, so the bindings
# always match it. Read the unstripped copy in target/.
rm -rf "$bindings"
cargo run -p dern-mobile --features bindgen --bin uniffi-bindgen -- \
	generate --library "target/$first_rust_target/release/libdern_mobile.so" \
	--language kotlin --no-format --out-dir "$bindings"

(cd android && "${GRADLE:-gradle}" --no-daemon "-PabiFilters=$abi_csv" "$gradle_task")

case "$gradle_task" in
assembleDebug)
	ls -l android/app/build/outputs/apk/debug/app-debug.apk
	;;
assembleRelease)
	ls -l android/app/build/outputs/apk/release/
	;;
bundleRelease)
	ls -l android/app/build/outputs/bundle/release/
	;;
esac
