#!/usr/bin/env bash
# Installs a release Android App Bundle on the one connected device or
# emulator as a universal APK and checks that the shrunk app starts: the
# application reaches its Rust core in onCreate (JNA loads, UniFFI checks
# its contract and checksums and registers the lock listener and clipboard
# sink), so an R8 rule that let JNA or the bindings be renamed crashes it
# here instead of on a user's phone.
#
# Usage:
#   scripts/android-release-smoke.sh <app-release.aab>
#
# The APK is signed with a throwaway key, so the device must not have Dern
# installed (adb refuses an install over another signer; uninstall it first
# only on a test device). Needs bundletool, keytool and adb (the Nix dev
# shell), and a device whose ABI the bundle carries: an arm64 phone for the
# Play bundle, or an x86_64 emulator for a bundle built with
# `scripts/android.sh --release --abis x86_64`.
set -euo pipefail

if [[ $# -ne 1 || "$1" == -* ]]; then
  sed -n '2,17p' "$0" >&2
  exit 2
fi
aab="$1"
if [[ ! -f "$aab" ]]; then
  echo "No bundle at $aab" >&2
  exit 2
fi
package=academy.rawkode.dern
activity="$package/.MainActivity"

for tool in bundletool keytool adb unzip; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "$tool not found: run inside the Nix dev shell (nix develop)." >&2
    exit 2
  fi
done

devices="$(adb devices | awk 'NR > 1 && $2 == "device" { print $1 }')"
if [[ "$(wc -w <<<"$devices")" -ne 1 ]]; then
  echo "Connect exactly one device or emulator (adb devices lists: ${devices:-none})." >&2
  exit 2
fi
if adb shell pm path "$package" >/dev/null 2>&1; then
  echo "$package is already installed on $devices; uninstall it first (on a test device only)." >&2
  exit 2
fi

work="$(mktemp -d "${TMPDIR:-/tmp}/dern-release-smoke.XXXXXX")"
trap 'rm -rf "$work"' EXIT
keytool -genkeypair -keystore "$work/smoke.jks" -storepass smoke-only -keypass smoke-only \
  -alias smoke -keyalg RSA -keysize 2048 -validity 1 -dname "CN=Dern release smoke" >/dev/null 2>&1
# The SDK's aapt2 rather than the one bundletool unpacks, which is
# dynamically linked and does not run on NixOS.
aapt2=()
sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
if [[ -n "$sdk" ]]; then
  build_tools="$(ls -d "$sdk"/build-tools/* 2>/dev/null | sort -V | tail -n 1 || true)"
  if [[ -x "$build_tools/aapt2" ]]; then
    aapt2=(--aapt2="$build_tools/aapt2")
  fi
fi
bundletool build-apks --bundle="$aab" --output="$work/app.apks" --mode=universal "${aapt2[@]}" \
  --ks="$work/smoke.jks" --ks-pass=pass:smoke-only --ks-key-alias=smoke --key-pass=pass:smoke-only
unzip -qq -o "$work/app.apks" universal.apk -d "$work"

adb install "$work/universal.apk" >/dev/null
adb logcat -b all -c
adb shell am start -W -n "$activity" >/dev/null
# The application's onCreate reaches Rust before the first frame; give a
# slow emulator time to show a crash.
for _ in $(seq 1 15); do
  sleep 1
  pid="$(adb shell pidof "$package" | tr -d '\r' || true)"
  [[ -n "$pid" ]] || break
done

failures=()
errors='UnsatisfiedLinkError|NoSuchMethodError|NoSuchFieldError|ClassNotFoundException|InternalException|checksum|contract version'
# The runtime's crash report names the process; the app's own log is read
# by its pid while it lives.
crash="$(adb logcat -d -b crash 2>/dev/null | grep -A30 "Process: $package" || true)"
if [[ -z "$pid" ]]; then
  failures+=("the app's process is gone")
  app_log="$crash"
else
  app_log="$(adb logcat -d --pid="$pid")"$'\n'"$crash"
fi
if [[ -n "$crash" ]]; then
  failures+=("the app crashed")
fi
if grep -Eiq "$errors" <<<"$app_log"; then
  failures+=("the app's log shows a JNA or UniFFI error")
fi
if ! adb shell dumpsys activity activities | grep -E "(topResumedActivity|mResumedActivity)" | grep -qF "$activity"; then
  failures+=("$activity is not the resumed activity")
fi

adb shell am force-stop "$package"
adb uninstall "$package" >/dev/null

if [[ ${#failures[@]} -gt 0 ]]; then
  grep -Ei -B2 -A20 "FATAL EXCEPTION|$errors" <<<"$app_log" | head -60 >&2 || true
  printf 'FAIL: %s\n' "${failures[@]}" >&2
  exit 1
fi
echo "$aab started on $devices ($(adb shell getprop ro.product.cpu.abi | tr -d '\r'), API $(adb shell getprop ro.build.version.sdk | tr -d '\r')) and reached its core."
