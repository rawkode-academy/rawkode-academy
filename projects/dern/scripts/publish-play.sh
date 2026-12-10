#!/usr/bin/env bash
# Builds a Play-signed multi-ABI release Android App Bundle (.aab) and uploads
# it to Google Play via Android Publisher API v3.
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/.." && pwd)"

missing=()
for var in \
  ANDROID_UPLOAD_KEYSTORE_BASE64 \
  ANDROID_UPLOAD_KEYSTORE_PASSWORD \
  ANDROID_UPLOAD_KEY_ALIAS \
  ANDROID_UPLOAD_KEY_PASSWORD; do
  if [[ -z "${!var:-}" ]]; then
    missing+=("$var")
  fi
done

if [[ -z "${GOOGLE_PLAY_SERVICE_ACCOUNT_JSON:-}" && -z "${GOOGLE_PLAY_SERVICE_ACCOUNT_PATH:-}" ]]; then
  missing+=("GOOGLE_PLAY_SERVICE_ACCOUNT_JSON (or GOOGLE_PLAY_SERVICE_ACCOUNT_PATH)")
fi

if [[ ${#missing[@]} -gt 0 ]]; then
  echo "Missing required Google Play publishing secrets/variables:" >&2
  printf '  - %s\n' "${missing[@]}" >&2
  echo "Store them in Infisical at /projects/dern (production) or export them locally." >&2
  exit 1
fi

keystore_file="$(mktemp "${TMPDIR:-/tmp}/dern-upload-keystore.XXXXXX.jks")"
trap 'rm -f "$keystore_file"' EXIT

printf '%s' "$ANDROID_UPLOAD_KEYSTORE_BASE64" | tr -d '[:space:]' | base64 -d >"$keystore_file"
chmod 600 "$keystore_file"

# Play rejects a versionCode it has seen before. CI run numbers start at 1, and
# the first bundles were uploaded by hand with low versionCodes, so CI builds
# start at 100.
if [[ -n "${DERN_BUILD_NUMBER:-}" ]]; then
  build_number="$DERN_BUILD_NUMBER"
elif [[ -n "${GITHUB_RUN_NUMBER:-}" ]]; then
  build_number=$((GITHUB_RUN_NUMBER + 100))
else
  build_number="$(git -C "$repo_root" rev-list --count HEAD)"
fi
release_name="${DERN_RELEASE_NAME:-${GITHUB_SHA:-local}}"

export DERN_REQUIRE_RELEASE_SIGNING=true
export DERN_KEYSTORE_PATH="$keystore_file"
export DERN_KEYSTORE_PASSWORD="$ANDROID_UPLOAD_KEYSTORE_PASSWORD"
export DERN_KEY_ALIAS="$ANDROID_UPLOAD_KEY_ALIAS"
export DERN_KEY_PASSWORD="$ANDROID_UPLOAD_KEY_PASSWORD"
export DERN_ANDROID_ABIS="${DERN_ANDROID_ABIS:-arm64-v8a,armeabi-v7a}"
export DERN_BUILD_NUMBER="$build_number"

bash "$repo_root/scripts/flutter.sh" aab --with-rust-android

aab_path="$repo_root/apps/flutter/build/app/outputs/bundle/release/app-release.aab"
node "$repo_root/scripts/publish-play.mjs" \
  --package academy.rawkode.dern \
  --aab "$aab_path" \
  --track "${PLAY_TRACK:-internal}" \
  --status "${PLAY_RELEASE_STATUS:-auto}" \
  --release-name "$release_name"
