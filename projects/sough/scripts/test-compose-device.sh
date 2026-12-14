#!/usr/bin/env bash
# Preview sandbox only. Refuse existing installs, real devices and secondary users.
set -euo pipefail
cd "$(dirname "$0")/.."
pkg=academy.rawkode.sough.compose
[[ ${ANDROID_SERIAL:-} == emulator-* ]]
[[ $(adb shell getprop ro.kernel.qemu) == 1 ]]
[[ $(adb shell am get-current-user) == 0 ]]
installed=$(adb shell pm list packages)
if grep -Fxq "package:$pkg" <<<"$installed" || grep -Fxq "package:$pkg.test" <<<"$installed"; then
  echo 'Use a fresh disposable emulator.' >&2
  exit 1
fi
fixture=$(mktemp -d)
export CARGO_PROFILE_DEV_DEBUG=0
cargo run --locked -p sough-mobile --features bindgen --example android_fixture -- "$fixture/sough"
python3 - "$fixture/sough/tone.wav" <<'PY'
import math, struct, sys, wave
with wave.open(sys.argv[1], "wb") as wav:
    wav.setparams((1, 2, 8000, 0, "NONE", ""))
    wav.writeframes(b"".join(struct.pack("<h", int(256 * math.sin(i * math.pi / 10))) for i in range(240000)))
PY
apk=(apps/android/build/outputs/apk/debug/*.apk)
test_apk=(apps/android/build/outputs/apk/androidTest/debug/*.apk)
adb install -t "${apk[0]}"
adb install -t "${test_apk[0]}"
adb shell run-as "$pkg" mkdir -p files
tar -cf - -C "$fixture" sough | adb shell -T run-as "$pkg" tar -xf - -C files
run_test() {
  adb shell am instrument -w -e class "academy.rawkode.sough.InstallOverTest#$1" \
    "$pkg.test/androidx.test.runner.AndroidJUnitRunner" | tee "$fixture/$1.log"
  grep -Fq 'OK (1 test)' "$fixture/$1.log"
}
run_test seedKey
adb install -t -r "${apk[0]}"
run_test verifyAfterReinstall
