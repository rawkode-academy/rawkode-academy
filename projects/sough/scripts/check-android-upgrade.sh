#!/usr/bin/env bash
# Ephemeral GitHub-hosted runner only. Do not attach to an existing device.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ ${GITHUB_ACTIONS:-} == true && ${SOUGH_RUNNER:-} == github-hosted ]]
test -c /dev/kvm
if [[ ! -w /dev/kvm ]]; then
  sudo chgrp "$(id -gn)" /dev/kvm
  sudo chmod g+rw /dev/kvm
fi
export CARGO_PROFILE_DEV_DEBUG=0
scripts/build-migration-pair.sh x86_64
gradle --stop
image='system-images;android-34;default;x86_64'
sdkmanager "emulator" "$image"
# Some command line tools default to ~/.config/.android while the emulator
# still looks in ~/.android. Pin both the descriptor and data directories.
export ANDROID_USER_HOME="$RUNNER_TEMP/sough-android"
export ANDROID_AVD_HOME="$ANDROID_USER_HOME/avd"
mkdir -p "$ANDROID_AVD_HOME"
data="$ANDROID_AVD_HOME/sough-upgrade.avd"
echo no | avdmanager create avd -n sough-upgrade -k "$image" -p "$data" -d pixel_5
test -f "$data/config.ini"
if [[ ! -f "$ANDROID_AVD_HOME/sough-upgrade.ini" ]]; then
  printf 'avd.ini.encoding=UTF-8\npath=%s\ntarget=android-34\n' "$data" > "$ANDROID_AVD_HOME/sough-upgrade.ini"
fi
"$ANDROID_HOME/emulator/emulator" -list-avds | grep -Fx sough-upgrade
adb start-server
export ANDROID_SERIAL=emulator-5558
"$ANDROID_HOME/emulator/emulator" -avd sough-upgrade -port 5558 -no-snapshot -no-audio \
  -no-window -no-boot-anim -gpu swiftshader_indirect -accel on > "$RUNNER_TEMP/boot.log" 2>&1 &
emulator_pid=$!
trap 'kill "$emulator_pid" 2>/dev/null || true' EXIT
for _ in {1..120}; do
  if [[ $(adb shell getprop sys.boot_completed 2>/dev/null) == 1 ]]; then break; fi
  if ! kill -0 "$emulator_pid"; then tail -50 "$RUNNER_TEMP/boot.log"; exit 1; fi
  sleep 2
done
if [[ $(adb shell getprop sys.boot_completed) != 1 ]]; then tail -50 "$RUNNER_TEMP/boot.log"; exit 1; fi
adb shell cmd connectivity airplane-mode enable
adb shell svc wifi disable
adb shell svc data disable
adb shell input keyevent 82
for scale in window_animation_scale transition_animation_scale animator_duration_scale; do
  adb shell settings put global "$scale" 0
done
scripts/test-compose-device.sh || {
  adb logcat -d -t 500 AndroidRuntime:E TestRunner:E '*:S'
  exit 1
}
