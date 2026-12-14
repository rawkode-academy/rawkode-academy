# Sough Android preview · parity v1

This standalone Kotlin/JVM build uses the same Rust client, Media3 library service,
Auto catalogue, refresh scheduler and resources as the Flutter Android app. Gradle
copies an explicit list of shared Kotlin files. There is no Flutter SDK dependency
or fallback client. Only the debug variant exists.

## Run the preview

Use JDK 17 or 21, Gradle 9.5.0, Android SDK 36 with build tools 36.0.0, NDK
28.2.13676358, stable Rust and cargo-ndk 4.1.2. Set ANDROID_HOME and
ANDROID_NDK_HOME. Run `cuenv sync -A` at the repository root, then from
`projects/sough` run

```sh
rustup target add aarch64-linux-android
scripts/check-compose.sh
gradle -p apps/android installDebug
```

For an x86_64 emulator install the Rust target `x86_64-linux-android` and run
`gradle -p apps/android -Psough.abi=x86_64 assembleDebug assembleDebugAndroidTest`.
The phone launcher shows **Sough Preview**. Add a public feed, browse Library,
open a cached article, or select Episodes → Queue → Up Next → Play. Reading
uses the stored plain text and leaves read state untouched. Queue changes use
the engine's existing outbox. There is no new foreground sync loop.

Iterate with `gradle -p apps/android assembleDebug`. The buildEngine task tracks
the Rust workspace, lockfile, script and ABI. It skips Cargo and binding generation
on UI edits. Run `gradle -p apps/android clean` after changing native toolchains.
The APK is under `apps/android/build/outputs/apk/debug/`.

## Compatibility checks

The preview ID `academy.rawkode.sough.compose` gives the app a separate UID,
private files and Android Keystore. It cannot see an installed user's library.
The host fixture creates a new directory, writes the current schema through Rust
and reopens it with SoughClient. Only the host test adds a synthetic grant.
There is no real sign-in or token refresh.

On a fresh disposable emulator, build both APKs as above, then run
`ANDROID_SERIAL=emulator-5554 scripts/test-compose-device.sh` with the correct
serial. It refuses an existing preview install. It seeds an offline database and
local WAV, writes a dummy key through BriefingStorage, reinstalls the same preview
APK with adb install -r, verifies decryption and library contents, recreates the
reader activity and checks that Media3 advances the persisted position. This
tests the preview sandbox only.

Before any switch, use a disposable legacy Flutter build and native build with
the **same** application ID, same test certificate, Android user and increasing
version code on a clean offline emulator. The release identity remains
`academy.rawkode.sough` with its existing Play signing lineage. Never install a
debug build over a real user's app. Seed via the old client, record IDs, saves,
ordered queue, progress, downloads, outbox, refresh settings and a fake session.
Set a dummy briefing key with the legacy code. Force-stop, install over without
clearing data, launch and compare via the native client. Verify decryption,
background job ownership, reboot, process death and rollback separately.
Keep the same Application, `filesDir/sough/sough.db`, adjacent
`oauth_session.json` (0600), download paths, `feed_refresh` and
`sough_briefings` preferences, Keystore alias and associated data. Do not copy,
rename, reset or migrate them on startup. Keep backup disabled.

## Remaining slices and release gates

- [ ] Verify the actual Flutter-to-native upgrade, signing continuity and rollback.
- [ ] Complete library editing, OPML, read state, saves, search and rich article links.
- [ ] Add OAuth browser return, deep links, account controls, sync conflicts and reset handling.
- [ ] Expose persisted background refresh settings. Verify reboot, offline retry and foreground sync.
- [ ] Verify Android Auto browse, controls, resumption and Mark played advancement.
      Add queue editing, sustained playback, downloads and playback preferences.
- [ ] Restore Nano ranking, Notebook export and briefings. Paid generation stays disabled here.
- [ ] Review accessibility, large screens, themes and device evidence before any Play change.

Flutter Web, Flutter Android and both existing Play tracks remain independent.
