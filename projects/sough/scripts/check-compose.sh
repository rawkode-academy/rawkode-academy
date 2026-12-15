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
aab=apps/android/build/outputs/bundle/release/android-release.aab
test -s "$aab"
unzip -Z1 "$aab" >apps/android/build/release-contents.txt
grep -Fx 'base/lib/arm64-v8a/libsough_mobile.so' apps/android/build/release-contents.txt
grep -Fx 'base/lib/armeabi-v7a/libsough_mobile.so' apps/android/build/release-contents.txt
unzip -p "$aab" base/manifest/AndroidManifest.xml | strings | grep -Fq 'academy.rawkode.sough'
