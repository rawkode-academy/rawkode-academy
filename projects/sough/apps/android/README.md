# Sough for Android

Native Kotlin and Jetpack Compose (Material 3) over the shared Rust engine through
the generated UniFFI `SoughClient`. It ships to Google Play as `academy.rawkode.sough`.
There is no Flutter app, Dart engine or channel bridge.

## Build

Use JDK 17 or 21, Gradle 9.5.0, SDK 36, build tools 36.0.0, NDK 28.2.13676358,
stable Rust and cargo-ndk 4.1.2, with `ANDROID_HOME` and `ANDROID_NDK_HOME` set.
From `projects/sough`:

```sh
rustup target add aarch64-linux-android
scripts/check-compose.sh                # Rust fixture, JVM tests, screenshots, debug APK
gradle -p apps/android installDebug     # side-by-side preview
```

The debug build installs as `academy.rawkode.sough.compose` ("Sough Preview") with
its own storage and Keystore. For an x86_64 emulator add that Rust target and pass
`-Psough.abi=x86_64`. To enable NotebookLM export pass `-Psough.notebookProject=PROJECT`
with an authorised project and matching OAuth configuration.

## Release

`scripts/publish-play.sh` builds the Play bundle and uploads it:

```sh
gradle -p apps/android -Psough.release=true -Psough.versionCode=NNN bundleRelease
```

A release uses the real application id, both ARM ABIs (`arm64-v8a`, `armeabi-v7a`)
and the upload key from `SOUGH_KEYSTORE_PATH`, `SOUGH_KEYSTORE_PASSWORD`,
`SOUGH_KEY_ALIAS` and `SOUGH_KEY_PASSWORD`. It refuses an unsigned build when
`SOUGH_REQUIRE_RELEASE_SIGNING=true`. The version code must be higher than any
code already on Play (CI uses the run number plus 100).

Existing installs keep their data: the app reopens `filesDir/sough/sough.db`,
`oauth_session.json`, Rust downloads, `noBackupFilesDir/briefings`, and the
`sough_briefings`, `feed_refresh`, `article_priority` and `sough_appearance_prefs`
preferences. Tink uses the existing `android-keystore://sough.elevenlabs` alias.
Never uninstall, clear storage, downgrade or recreate the upload key.

## Design

Rawkode Academy brand tokens (navy and pink, Besley headings, Figtree text, square
radii). A Robolectric test renders the main screens in light and dark; CI uploads the
PNGs in the `sough-compose-debug` artifact. Dialogs are not captured.

## Not yet verified on hardware

Reboot behaviour, real Android Auto and Nano hardware, live OAuth and PDS access,
and the upgrade from the last Flutter build on a physical device.
