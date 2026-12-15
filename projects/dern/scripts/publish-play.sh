#!/usr/bin/env bash
# Builds the native Android app (apps/android) as an upload-signed multi-ABI
# release Android App Bundle (.aab), checks it offline with
# scripts/android-verify-bundle.sh, and uploads it to Google Play via Android
# Publisher API v3.
#
# PLAY_MODE=validate-only (the default) uploads into a Play edit, validates it
# and deletes it without committing; PLAY_MODE=publish commits the release to
# PLAY_TRACK. DERN_VERSION_CODE_FLOOR (the highest versionCode Play has seen)
# and ANDROID_UPLOAD_CERT_SHA256 (the upload certificate's fingerprint) are
# required: the bundle check fails closed without them.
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

for var in DERN_VERSION_CODE_FLOOR ANDROID_UPLOAD_CERT_SHA256; do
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
  echo "Store the secrets in Infisical at /projects/dern (production) and the" >&2
  echo "DERN_VERSION_CODE_FLOOR and ANDROID_UPLOAD_CERT_SHA256 repository variables" >&2
  echo "in GitHub, or export them locally." >&2
  exit 1
fi

play_mode="${PLAY_MODE:-validate-only}"
case "$play_mode" in
  validate-only) publish_args=(--validate-only) ;;
  publish) publish_args=() ;;
  *)
    echo "PLAY_MODE must be validate-only or publish, not \"$play_mode\"." >&2
    exit 1
    ;;
esac

keystore_file="$(mktemp "${TMPDIR:-/tmp}/dern-upload-keystore.XXXXXX.jks")"
trap 'rm -f "$keystore_file"' EXIT

printf '%s' "$ANDROID_UPLOAD_KEYSTORE_BASE64" | tr -d '[:space:]' | base64 -d >"$keystore_file"
chmod 600 "$keystore_file"

# Play rejects a versionCode it has seen before. CI run numbers start at 1, and
# the first bundles were uploaded by hand with low versionCodes, so CI builds
# start at 100. The run number counts per workflow file, so the playRelease
# pipeline keeps its name and the sequence continues from the Flutter builds.
if [[ -n "${DERN_BUILD_NUMBER:-}" ]]; then
  build_number="$DERN_BUILD_NUMBER"
elif [[ -n "${GITHUB_RUN_NUMBER:-}" ]]; then
  build_number=$((GITHUB_RUN_NUMBER + 100))
else
  build_number="$(git -C "$repo_root" rev-list --count HEAD)"
fi
release_name="${DERN_RELEASE_NAME:-${GITHUB_SHA:-local}}"
# The Flutter app's versionName (apps/flutter/pubspec.yaml), so users see the
# same version line.
build_name="${DERN_BUILD_NAME:-0.1.0}"

export DERN_REQUIRE_RELEASE_SIGNING=true
export DERN_KEYSTORE_PATH="$keystore_file"
export DERN_KEYSTORE_PASSWORD="$ANDROID_UPLOAD_KEYSTORE_PASSWORD"
export DERN_KEY_ALIAS="$ANDROID_UPLOAD_KEY_ALIAS"
export DERN_KEY_PASSWORD="$ANDROID_UPLOAD_KEY_PASSWORD"
export DERN_ANDROID_ABIS="arm64-v8a,armeabi-v7a"

# Strict dependency verification checks nothing without the metadata file,
# and this build runs beside the upload key, so refuse to build without it.
verification_metadata="$repo_root/apps/android/gradle/verification-metadata.xml"
if [[ ! -s "$verification_metadata" ]]; then
  echo "$verification_metadata is missing: Gradle would resolve every dependency unverified." >&2
  exit 1
fi

# Every release rebuilds dern-mobile and its bindings from source with the
# release profile; nothing comes from a cache.
bash "$repo_root/scripts/android.sh" --release --abis "$DERN_ANDROID_ABIS"
(
  cd "$repo_root/apps/android"
  ./gradlew --no-daemon --no-build-cache --dependency-verification strict \
    -Pdern.buildNumber="$build_number" -Pdern.buildName="$build_name" :app:bundleRelease
)

aab_path="$repo_root/apps/android/app/build/outputs/bundle/release/app-release.aab"
bash "$repo_root/scripts/android-verify-bundle.sh" "$aab_path"

# The uploader compares the bundle's own versionCode with the highest Play has
# seen, so read it from the manifest rather than trusting $build_number.
version_code="$(bundletool dump manifest --bundle="$aab_path" --xpath=/manifest/@android:versionCode | tr -d '[:space:]')"

node "$repo_root/scripts/publish-play.mjs" \
  --package academy.rawkode.dern \
  --aab "$aab_path" \
  --version-code "$version_code" \
  --track "${PLAY_TRACK:-internal}" \
  --status "${PLAY_RELEASE_STATUS:-auto}" \
  --release-name "$release_name" \
  "${publish_args[@]}"
