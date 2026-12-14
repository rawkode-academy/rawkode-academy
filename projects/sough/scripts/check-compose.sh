#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_PROFILE_DEV_DEBUG=0
cargo test --locked -p sough-mobile --features bindgen --example android_fixture
gradle -p apps/android testDebugUnitTest assembleDebug assembleDebugAndroidTest
apk=(apps/android/build/outputs/apk/debug/*.apk)
test "${#apk[@]}" = 1
unzip -Z1 "${apk[0]}" >apps/android/build/debug-contents.txt
grep -Fx 'lib/arm64-v8a/libsough_mobile.so' apps/android/build/debug-contents.txt
grep -Fx 'lib/arm64-v8a/libjnidispatch.so' apps/android/build/debug-contents.txt
if grep -E 'libflutter[.]so|flutter_assets/' apps/android/build/debug-contents.txt; then
    echo 'Unexpected Flutter runtime in Compose APK' >&2
    exit 1
fi
