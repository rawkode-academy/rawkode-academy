#!/usr/bin/env bash
# Migration sandbox only. Refuse existing installs, real devices and secondary users.
set -euo pipefail
cd "$(dirname "$0")/.."
pkg=academy.rawkode.sough.migration
[[ ${ANDROID_SERIAL:-} == emulator-* ]]
[[ $(adb shell getprop ro.kernel.qemu) == 1 ]]
[[ $(adb shell am get-current-user) == 0 ]]
[[ $(adb shell getprop sys.boot_completed) == 1 ]]
installed=$(adb shell pm list packages)
grep -Fxq 'package:android' <<<"$installed"
pair=apps/android/build/pair
for apk in flutter compose test; do test -s "$pair/$apk.apk"; done
for apk in flutter compose; do
  "$ANDROID_HOME/build-tools/36.0.0/aapt" dump badging "$pair/$apk.apk" > "$pair/$apk.badging"
  grep -F "package: name='$pkg'" "$pair/$apk.badging"
done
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
adb install --no-streaming -t "$pair/flutter.apk"
adb shell run-as "$pkg" mkdir -p files
tar -cf - -C "$fixture" sough | adb shell -T run-as "$pkg" tar -xf - -C files
session() {
  adb exec-out run-as "$pkg" cat files/sough/oauth_session.json | cmp - "$fixture/sough/oauth_session.json"
}
session
adb shell am start -W -n "$pkg/academy.rawkode.sough.MainActivity"
adb shell pidof "$pkg"
for _ in $(seq 1 90); do
  if adb shell run-as "$pkg" test -f shared_prefs/feed_refresh.xml; then break; fi
  sleep 2
done
adb shell run-as "$pkg" test -f shared_prefs/sough_briefings.xml
adb shell run-as "$pkg" test -f shared_prefs/feed_refresh.xml
adb shell am force-stop "$pkg"
session
adb install --no-streaming -t -r "$pair/compose.apk"
adb install --no-streaming -t "$pair/test.apk"
session
run_test() {
  adb shell am instrument -w -e class "academy.rawkode.sough.InstallOverTest#$1" \
    "$pkg.test/androidx.test.runner.AndroidJUnitRunner" | tee "$fixture/$1.log"
  grep -Fq 'OK (1 test)' "$fixture/$1.log"
}
run_test verifyAfterReinstall
adb shell am force-stop "$pkg"
session
run_test verifyAfterRestart
session
