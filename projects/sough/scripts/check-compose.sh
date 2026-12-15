#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_PROFILE_DEV_DEBUG=0
cargo test --locked -p sough-mobile --features bindgen --example android_fixture
gradle -p apps/android testDebugUnitTest assembleDebug
apk=(apps/android/build/outputs/apk/debug/*.apk)
test "${#apk[@]}" = 1
unzip -Z1 "${apk[0]}" >apps/android/build/debug-contents.txt
grep -Fx 'lib/arm64-v8a/libsough_mobile.so' apps/android/build/debug-contents.txt
grep -Fx 'lib/arm64-v8a/libjnidispatch.so' apps/android/build/debug-contents.txt
# The Play bundle: real application id, both ARM ABIs, unsigned here (the upload key only exists in the release job).
gradle -p apps/android -Psough.release=true -Psough.versionCode=125 bundleRelease
aab=apps/android/build/outputs/bundle/release/sough-native-release.aab
test -s "$aab"
unzip -Z1 "$aab" >apps/android/build/release-contents.txt
grep -Fx 'base/lib/arm64-v8a/libsough_mobile.so' apps/android/build/release-contents.txt || { echo "arm64 engine missing from bundle" >&2; cat apps/android/build/release-contents.txt >&2; exit 1; }
grep -Fx 'base/lib/armeabi-v7a/libsough_mobile.so' apps/android/build/release-contents.txt || { echo "armv7 engine missing from bundle" >&2; exit 1; }
unzip -p "$aab" base/manifest/AndroidManifest.xml >apps/android/build/release-manifest.pb
grep -aFq 'academy.rawkode.sough' apps/android/build/release-manifest.pb || { echo "package id missing from bundle manifest" >&2; strings apps/android/build/release-manifest.pb | head -20 >&2; exit 1; }
