#!/usr/bin/env bash
# Build the actual Flutter host from an isolated copy, including its Rust library.
set -euo pipefail
cd "$(dirname "$0")/.."
unset SOUGH_KEYSTORE_PATH SOUGH_REQUIRE_RELEASE_SIGNING
abi=${1:-x86_64}
case "$abi" in
  x86_64) platform=android-x64 ;;
  arm64-v8a) platform=android-arm64 ;;
  *) exit 2 ;;
esac
gradle -p apps/android -Psough.migration=true -Psough.abi="$abi" buildEngine
out="$PWD/apps/android/build/pair"
mkdir -p "$out"
tmp=$(mktemp -d)
git archive HEAD apps/flutter | tar -xf - -C "$tmp"
legacy="$tmp/apps/flutter"
app="$legacy/android/app"
cp -r apps/android/build/engine/jniLibs "$app/src/main/"
mkdir -p "$app/build/generated"
cp -r apps/android/build/engine/bindings "$app/build/generated/uniffi"
sed -i 's/applicationId = "academy.rawkode.sough"/applicationId = "academy.rawkode.sough.migration"/' "$app/build.gradle.kts"
grep -q 'applicationId = "academy.rawkode.sough.migration"' "$app/build.gradle.kts"
# Only the disposable Flutter copy writes test keys, before the first activity.
python3 - "$app/src/main/kotlin/academy/rawkode/sough/SoughApplication.kt" <<'PY'
import pathlib,sys
p=pathlib.Path(sys.argv[1])
p.write_text(p.read_text().replace('super.onCreate()', '''super.onCreate()
        check(packageName == "academy.rawkode.sough.migration")
        kotlinx.coroutines.runBlocking(kotlinx.coroutines.Dispatchers.IO) {
            check(client.accountStatus().handle == "fixture.example")
            check(client.listSubscriptions().size == 2)
            check(client.listQueue().map { it.title } == listOf("Test tone", "Second tone"))
            check(client.savedItems().single().readLater)
        }
        if (!BriefingStorage(this).hasKey()) {
            BriefingStorage(this).apply {
                setKey("synthetic-local-value")
                setKey("synthetic-gemini", BriefingStorage.Provider.GEMINI)
                setVoices("firstFixture", "secondFixture")
            }
            getSharedPreferences("article_priority", MODE_PRIVATE).edit().putString("prompt", "fixture").commit()
            getSharedPreferences("sough_appearance_prefs", MODE_PRIVATE).edit().putString("themePreset", "nord").commit()
            feedRefresh.setMinutes(360)
        }'''))
PY
(
  cd "$legacy"
  flutter pub get
  SOUGH_ANDROID_ABIS="$abi" flutter build apk --debug --target-platform "$platform" --build-number 101
  cp build/app/outputs/flutter-apk/app-debug.apk "$out/flutter.apk"
)
gradle -p apps/android -Psough.migration=true -Psough.abi="$abi" assembleDebug assembleDebugAndroidTest
cp apps/android/build/outputs/apk/debug/*.apk "$out/compose.apk"
cp apps/android/build/outputs/apk/androidTest/debug/*.apk "$out/test.apk"
cd "$out"
tools="$ANDROID_HOME/build-tools/36.0.0"
verify() {
  "$tools/aapt" dump badging "$1" > "$1.badging"
  grep -F "package: name='academy.rawkode.sough.migration' versionCode='$2'" "$1.badging"
  "$tools/apksigner" verify --print-certs "$1" | grep 'certificate SHA-256 digest:' > "$1.cert"
  unzip -Z1 "$1" > "$1.files"
  grep -Fx "lib/$abi/libsough_mobile.so" "$1.files"
}
verify flutter.apk 101
verify compose.apk 102
cmp flutter.apk.cert compose.apk.cert
grep -Fx "lib/$abi/libflutter.so" flutter.apk.files
if grep -q 'libflutter.so' compose.apk.files; then exit 1; fi
sha256sum ./*.apk
