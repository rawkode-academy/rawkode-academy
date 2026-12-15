#!/usr/bin/env bash
# Checks a release Android App Bundle before it goes to Google Play. Offline:
# bundletool, keytool, llvm-readelf (from the NDK) and dexdump (from the
# build tools), all in the Nix dev shell.
#
# Usage:
#   scripts/android-verify-bundle.sh <app-release.aab>
#
# Needs the upload keystore the bundle was signed with: DERN_KEYSTORE_PATH,
# DERN_KEYSTORE_PASSWORD and DERN_KEY_ALIAS, as scripts/publish-play.sh sets
# them for Gradle. The expected signer is that key's certificate. Fails when:
#   - libdern_mobile.so is missing for arm64-v8a or armeabi-v7a, or any ABI
#     directory exists without it;
#   - any .so has an ELF LOAD segment aligned below 16 KB (0x4000);
#   - the manifest asks for CAMERA, READ_USER_DICTIONARY or READ_CONTACTS,
#     carries flutterEmbedding, or allowBackup or usesCleartextTraffic is not
#     false;
#   - the dex files lack academy.rawkode.dern.core.DernClient (the real UniFFI
#     bindings) or contain any io.flutter class;
#   - R8 renamed or removed a name JNA and UniFFI resolve by reflection or
#     from native code: the native methods UniffiLib and
#     IntegrityCheckingUniffiLib register by name, RustBuffer's fields that
#     @Structure.FieldOrder lists, and the JNA classes and members
#     libjnidispatch.so looks up;
#   - the manifest has no numeric versionCode;
#   - the bundle is not signed by exactly the upload key's certificate.
# Prints every failure, then exits 1 if there was one.
set -euo pipefail

if [[ $# -ne 1 || "$1" == -* ]]; then
  sed -n '2,27p' "$0" >&2
  exit 2
fi
aab="$1"
if [[ ! -f "$aab" ]]; then
  echo "No bundle at $aab" >&2
  exit 2
fi

required_abis=(arm64-v8a armeabi-v7a)
forbidden_permissions=(
  android.permission.CAMERA
  android.permission.READ_USER_DICTIONARY
  android.permission.READ_CONTACTS
)

sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
ndk="${ANDROID_NDK_HOME:-}"
if [[ -z "$ndk" && -n "$sdk" ]]; then
  ndk="$(ls -d "$sdk/ndk/"* 2>/dev/null | sort -V | tail -n 1 || true)"
fi

find_tool() {
  local name="$1"
  shift
  local candidate
  for candidate in "$@"; do
    if [[ -x "$candidate" ]]; then
      echo "$candidate"
      return
    fi
  done
  if command -v "$name" >/dev/null 2>&1; then
    command -v "$name"
    return
  fi
  echo "$name not found: run inside the Nix dev shell (nix develop)." >&2
  exit 2
}

bundletool="${BUNDLETOOL:-$(find_tool bundletool)}"
keytool="$(find_tool keytool "${JAVA_HOME:-/nonexistent}/bin/keytool")"
readelf="$(find_tool llvm-readelf "$ndk"/toolchains/llvm/prebuilt/*/bin/llvm-readelf)"
dexdump="$(find_tool dexdump $(ls -d "$sdk"/build-tools/* 2>/dev/null | sort -V -r | sed 's|$|/dexdump|'))"

failures=()
fail() {
  failures+=("$1")
  echo "FAIL: $1" >&2
}

# The expected signer: the upload key's certificate, read from the keystore.
# The password goes to keytool through the environment, never the command
# line.
expected_cert=""
if [[ -z "${DERN_KEYSTORE_PATH:-}" || -z "${DERN_KEYSTORE_PASSWORD:-}" || -z "${DERN_KEY_ALIAS:-}" ]]; then
  fail "DERN_KEYSTORE_PATH, DERN_KEYSTORE_PASSWORD and DERN_KEY_ALIAS must name the upload key"
elif ! key_listing="$("$keytool" -list -v -keystore "$DERN_KEYSTORE_PATH" -storepass:env DERN_KEYSTORE_PASSWORD -alias "$DERN_KEY_ALIAS" 2>/dev/null)"; then
  fail "keytool could not read $DERN_KEY_ALIAS from the upload keystore"
else
  expected_cert="$(sed -n 's/^[[:space:]]*SHA256:[[:space:]]*//p' <<<"$key_listing" | head -n 1 | tr -d ':[:space:]' | tr '[:lower:]' '[:upper:]')"
  if [[ ! "$expected_cert" =~ ^[0-9A-F]{64}$ ]]; then
    fail "keytool printed no SHA-256 fingerprint for $DERN_KEY_ALIAS"
    expected_cert=""
  fi
fi

work="$(mktemp -d "${TMPDIR:-/tmp}/dern-verify-bundle.XXXXXX")"
trap 'rm -rf "$work"' EXIT
if ! unzip -qq -o "$aab" 'base/lib/*' 'base/dex/*' -d "$work" 2>/dev/null; then
  # unzip exits non-zero when a pattern matches nothing; the checks below
  # report what is missing.
  true
fi

# Native libraries: every required ABI, and no ABI without dern-mobile.
lib_root="$work/base/lib"
for abi in "${required_abis[@]}"; do
  if [[ ! -f "$lib_root/$abi/libdern_mobile.so" ]]; then
    fail "base/lib/$abi/libdern_mobile.so is missing"
  fi
done
if [[ -d "$lib_root" ]]; then
  for dir in "$lib_root"/*/; do
    abi="$(basename "$dir")"
    if [[ ! -f "$dir/libdern_mobile.so" ]]; then
      fail "base/lib/$abi has native libraries but no libdern_mobile.so"
    fi
  done
fi

# 16 KB pages: every LOAD segment of every library aligned to at least 0x4000.
while IFS= read -r -d '' library; do
  relative="${library#"$work/"}"
  if ! headers="$("$readelf" --program-headers --wide "$library" 2>&1)"; then
    fail "$relative is not a readable ELF file"
    continue
  fi
  alignments="$(awk '$1 == "LOAD" { print $NF }' <<<"$headers")"
  if [[ -z "$alignments" ]]; then
    fail "$relative has no LOAD segment"
    continue
  fi
  while IFS= read -r alignment; do
    if (( alignment < 0x4000 )); then
      fail "$relative has a LOAD segment aligned to $alignment, below 16 KB (0x4000)"
    fi
  done <<<"$alignments"
done < <(find "$work/base" -name '*.so' -print0 2>/dev/null)

# Manifest.
if ! manifest="$("$bundletool" dump manifest --bundle="$aab" 2>&1)"; then
  fail "bundletool could not read the manifest: $manifest"
  manifest=""
fi
for permission in "${forbidden_permissions[@]}"; do
  if grep -q "\"$permission\"" <<<"$manifest"; then
    fail "the manifest asks for $permission"
  fi
done
if grep -q 'flutterEmbedding' <<<"$manifest"; then
  fail "the manifest carries flutterEmbedding"
fi
manifest_value() {
  "$bundletool" dump manifest --bundle="$aab" --xpath="$1" 2>/dev/null | tr -d '[:space:]'
}
for attribute in allowBackup usesCleartextTraffic; do
  value="$(manifest_value "/manifest/application/@android:$attribute")"
  if [[ "$value" != "false" ]]; then
    fail "android:$attribute is \"$value\", not false"
  fi
done
version_code="$(manifest_value /manifest/@android:versionCode)"
if [[ ! "$version_code" =~ ^[0-9]+$ ]]; then
  fail "the manifest has no numeric versionCode (got \"$version_code\")"
fi

# Dex: the real bindings compiled in, nothing from Flutter.
dex_files=()
while IFS= read -r -d '' dex; do
  dex_files+=("$dex")
done < <(find "$work/base/dex" -name '*.dex' -print0 2>/dev/null)
if [[ ${#dex_files[@]} -eq 0 ]]; then
  fail "the bundle has no dex files"
else
  classes="$work/classes.txt"
  members="$work/members.txt"
  : >"$classes"
  : >"$members"
  for dex in "${dex_files[@]}"; do
    if ! dump="$("$dexdump" "$dex" 2>/dev/null)"; then
      fail "dexdump could not read ${dex#"$work/"}"
      continue
    fi
    sed -n "s/^ *Class descriptor *: '\(.*\)'$/\1/p" <<<"$dump" >>"$classes"
    # "<class> <member>" for every field and method, as dexdump lists them
    # under "#n : (in <class>)".
    awk '
      /^ *#[0-9]+ *: \(in L[^)]*\)$/ { owner = $0; sub(/^.*\(in /, "", owner); sub(/\)$/, "", owner); next }
      owner != "" && /^ *name *: '"'"'/ { name = $0; sub(/^[^'"'"']*'"'"'/, "", name); sub(/'"'"'$/, "", name); print owner " " name; owner = "" }
    ' <<<"$dump" >>"$members"
  done
  if ! grep -qxF 'Lacademy/rawkode/dern/core/DernClient;' "$classes"; then
    fail "the dex files lack academy.rawkode.dern.core.DernClient: the UniFFI bindings are not compiled in"
  fi
  if grep -q '^Lio/flutter/' "$classes"; then
    fail "the dex files contain io.flutter classes"
  fi
  # Names JNA and UniFFI find at run time, so R8 must leave them as they
  # are. A missing one is a release that installs and then cannot reach
  # its core.
  reflected_members=(
    'Lacademy/rawkode/dern/core/UniffiLib; ffi_dern_mobile_rustbuffer_alloc'
    'Lacademy/rawkode/dern/core/UniffiLib; ffi_dern_mobile_rustbuffer_free'
    'Lacademy/rawkode/dern/core/IntegrityCheckingUniffiLib; ffi_dern_mobile_uniffi_contract_version'
    'Lacademy/rawkode/dern/core/RustBuffer; capacity'
    'Lacademy/rawkode/dern/core/RustBuffer; len'
    'Lacademy/rawkode/dern/core/RustBuffer; data'
    'Lcom/sun/jna/Native; register'
    'Lcom/sun/jna/Pointer; peer'
    'Lcom/sun/jna/Structure; getFieldOrder'
    'Lacademy/rawkode/dern/core/UniffiCallbackInterfaceLockListenerMethod0; callback'
    'Lacademy/rawkode/dern/core/uniffiCallbackInterfaceLockListener$uniffiFree; callback'
  )
  for member in "${reflected_members[@]}"; do
    if ! grep -qxF "$member" "$members"; then
      fail "the dex files lack ${member/ /.} under its own name: R8 renamed or removed what JNA and UniFFI look up at run time"
    fi
  done
fi

# Upload signature: exactly one signer, the expected certificate.
signers="$("$keytool" -printcert -jarfile "$aab" 2>&1 || true)"
mapfile -t fingerprints < <(sed -n 's/^[[:space:]]*SHA256:[[:space:]]*//p' <<<"$signers" | tr -d ':[:space:]' | tr '[:lower:]' '[:upper:]')
if [[ ${#fingerprints[@]} -eq 0 ]]; then
  fail "the bundle is not signed"
elif [[ ${#fingerprints[@]} -ne 1 ]]; then
  fail "the bundle has ${#fingerprints[@]} signer certificates, expected 1"
elif [[ -n "$expected_cert" && "${fingerprints[0]}" != "$expected_cert" ]]; then
  fail "the bundle is signed by ${fingerprints[0]}, not the upload certificate"
fi

if [[ ${#failures[@]} -gt 0 ]]; then
  echo "$aab failed ${#failures[@]} release check(s)." >&2
  exit 1
fi
echo "$aab passed the release checks (versionCode $version_code)."
