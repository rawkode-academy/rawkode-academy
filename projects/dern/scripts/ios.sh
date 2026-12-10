#!/usr/bin/env bash
# Builds the Dern iOS native FFI artifacts and Swift bindings:
#   1. Cross-compiles dern-cue-bridge's Go CUE evaluator as static archives
#      for iOS device (aarch64-apple-ios) and simulators (aarch64-apple-ios-sim,
#      x86_64-apple-ios).
#   2. Cross-compiles dern-mobile as static libraries (libdern_mobile.a) for
#      those three Apple targets.
#   3. Lipo-merges the simulator slices into a universal simulator static lib
#      and packages device + simulator slices into ios/DernMobileFFI.xcframework.
#   4. Generates Swift bindings (ios/Generated/dern_mobile.swift,
#      dern_mobileFFI.h, module.modulemap) via uniffi-bindgen.
#   5. Optionally builds/tests the Swift package and Xcode targets.
#
# Flags:
#   --bindings-only   Only build host library and regenerate ios/Generated/*
#   --skip-xcodebuild Build DernMobileFFI.xcframework + bindings without xcodebuild
#   --test            Also run `swift test` and `xcodebuild test` (macOS)
#   -h, --help        Show this help
set -euo pipefail

cd "$(dirname "$0")/.."

bindings_dir="ios/Generated"
xcframework_dir="ios/DernMobileFFI.xcframework"
deployment_target="${DERN_IOS_DEPLOYMENT_TARGET:-17.0}"
bindings_only=false
skip_xcodebuild=false
run_tests=false

while [[ $# -gt 0 ]]; do
	case "$1" in
	--bindings-only)
		bindings_only=true
		shift
		;;
	--skip-xcodebuild)
		skip_xcodebuild=true
		shift
		;;
	--test)
		run_tests=true
		shift
		;;
	-h|--help)
		sed -n '2,20p' "$0"
		exit 0
		;;
	*)
		echo "Unknown option: $1" >&2
		exit 2
		;;
	esac
done

host_os="$(uname -s)"

generate_swift_bindings() {
	local lib_path="$1"
	local tmp_out="$PWD/target/uniffi-swift-gen"
	rm -rf "$tmp_out" "$bindings_dir"
	mkdir -p "$tmp_out" "$bindings_dir"

	cargo run -p dern-mobile --features bindgen --bin uniffi-bindgen -- \
		generate --library "$lib_path" \
		--language swift --no-format --out-dir "$tmp_out"

	cp "$tmp_out/dern_mobile.swift" "$bindings_dir/dern_mobile.swift"
	cp "$tmp_out/dern_mobileFFI.h" "$bindings_dir/dern_mobileFFI.h"
	cp "$tmp_out/dern_mobileFFI.modulemap" "$bindings_dir/module.modulemap"
}

if [[ "$bindings_only" == "true" ]]; then
	cargo build -p dern-mobile
	if [[ "$host_os" == "Darwin" ]]; then
		host_lib="target/debug/libdern_mobile.dylib"
	else
		host_lib="target/debug/libdern_mobile.so"
	fi
	generate_swift_bindings "$host_lib"
	ls -lh "$bindings_dir"
	exit 0
fi

if [[ "$host_os" != "Darwin" ]]; then
	echo "Full iOS XCFramework builds require macOS with Xcode; run with --bindings-only on $host_os." >&2
	exit 1
fi

for tool in rustup cargo go lipo xcodebuild xcrun jq; do
	if ! command -v "$tool" >/dev/null 2>&1; then
		echo "Missing required tool: $tool" >&2
		exit 1
	fi
done

cue_bridge=$(dirname "$(cargo metadata --format-version 1 |
	jq -r '.packages[] | select(.name == "dern-cue-bridge") | .manifest_path')")

ios_targets=(
	"aarch64-apple-ios"
	"aarch64-apple-ios-sim"
	"x86_64-apple-ios"
)

for rust_target in "${ios_targets[@]}"; do
	if ! rustup target list --installed | grep -qx "$rust_target"; then
		rustup target add "$rust_target"
	fi
done

for rust_target in "${ios_targets[@]}"; do
	case "$rust_target" in
	aarch64-apple-ios)
		sdk="iphoneos"
		goarch="arm64"
		clang_arch="arm64"
		clang_triple="arm64-apple-ios${deployment_target}"
		min_flag="-miphoneos-version-min=${deployment_target}"
		;;
	aarch64-apple-ios-sim)
		sdk="iphonesimulator"
		goarch="arm64"
		clang_arch="arm64"
		clang_triple="arm64-apple-ios${deployment_target}-simulator"
		min_flag="-mios-simulator-version-min=${deployment_target}"
		;;
	x86_64-apple-ios)
		sdk="iphonesimulator"
		goarch="amd64"
		clang_arch="x86_64"
		clang_triple="x86_64-apple-ios${deployment_target}-simulator"
		min_flag="-mios-simulator-version-min=${deployment_target}"
		;;
	esac

	sdk_root="$(xcrun --sdk "$sdk" --show-sdk-path)"
	clang_bin="$(xcrun --sdk "$sdk" --find clang)"
	ar_bin="$(xcrun --sdk "$sdk" --find ar)"
	c_flags="-target ${clang_triple} -arch ${clang_arch} -isysroot ${sdk_root} ${min_flag}"

	bridge_dir="$PWD/target/cue-bridge-ios/$rust_target"
	rm -rf "$bridge_dir"
	mkdir -p "$bridge_dir/release"

	(
		cd "$cue_bridge"
		go_args=(-trimpath -buildmode=c-archive)
		if [[ -d vendor ]]; then
			go_args+=(-mod=vendor)
		fi
		env \
			CGO_ENABLED=1 \
			GOOS=ios \
			GOARCH="$goarch" \
			CC="$clang_bin $c_flags" \
			CXX="$(xcrun --sdk "$sdk" --find clang++) $c_flags" \
			AR="$ar_bin" \
			CGO_CFLAGS="$c_flags" \
			CGO_LDFLAGS="$c_flags" \
			IPHONEOS_DEPLOYMENT_TARGET="$deployment_target" \
			go build "${go_args[@]}" -o "$bridge_dir/release/libcue_bridge.a" bridge.go
	)

	target_env="${rust_target//-/_}"
	env \
		CUE_BRIDGE_PATH="$bridge_dir" \
		SDKROOT="$sdk_root" \
		IPHONEOS_DEPLOYMENT_TARGET="$deployment_target" \
		"CC_${target_env}=$clang_bin" \
		"AR_${target_env}=$ar_bin" \
		"CFLAGS_${target_env}=$c_flags" \
		cargo rustc -p dern-mobile --target "$rust_target" --release --crate-type staticlib
done

sim_universal="$PWD/target/ios-sim-universal/release"
rm -rf "$sim_universal"
mkdir -p "$sim_universal"
lipo -create \
	"target/aarch64-apple-ios-sim/release/libdern_mobile.a" \
	"target/x86_64-apple-ios/release/libdern_mobile.a" \
	-output "$sim_universal/libdern_mobile.a"

# Build host library to extract UniFFI metadata cleanly via library mode.
cargo build -p dern-mobile --release
generate_swift_bindings "target/release/libdern_mobile.dylib"

xcfw_headers="$PWD/target/ios-xcframework-headers"
rm -rf "$xcfw_headers" "$xcframework_dir"
mkdir -p "$xcfw_headers"
cp "$bindings_dir/dern_mobileFFI.h" "$xcfw_headers/dern_mobileFFI.h"
cp "$bindings_dir/module.modulemap" "$xcfw_headers/module.modulemap"

xcodebuild -create-xcframework \
	-library "target/aarch64-apple-ios/release/libdern_mobile.a" \
	-headers "$xcfw_headers" \
	-library "$sim_universal/libdern_mobile.a" \
	-headers "$xcfw_headers" \
	-output "$xcframework_dir"

if command -v xcodegen >/dev/null 2>&1; then
	(cd ios && xcodegen generate --spec project.yml)
fi

if [[ "$skip_xcodebuild" == "false" ]]; then
	if [[ "$run_tests" == "true" ]]; then
		(cd ios && swift test)
		xcodebuild test \
			-project ios/Dern.xcodeproj \
			-scheme Dern \
			-destination "platform=iOS Simulator,name=iPhone 16" \
			CODE_SIGNING_ALLOWED=NO
	else
		xcodebuild build \
			-project ios/Dern.xcodeproj \
			-scheme Dern \
			-destination "generic/platform=iOS Simulator" \
			CODE_SIGNING_ALLOWED=NO
	fi
fi

ls -ld "$xcframework_dir" "$bindings_dir"
