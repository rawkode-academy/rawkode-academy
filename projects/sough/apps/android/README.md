# Sough Android migration · parity v2

This standalone Kotlin/JVM app uses the generated UniFFI SoughClient, Jetpack
Compose and Material 3. Gradle takes shared Android sources from the Flutter
host by allowlist. The native app has no Dart engine or channel fallback.
Flutter Web and both Play paths continue to use the existing builds.

## Run

Use JDK 17 or 21, Gradle 9.5.0, SDK 36, build tools 36.0.0, NDK 28.2.13676358,
stable Rust and cargo-ndk 4.1.2. Set ANDROID_HOME and ANDROID_NDK_HOME. Run
`cuenv sync -A` from the repository root, then from `projects/sough` run

```sh
rustup target add aarch64-linux-android
scripts/check-compose.sh
gradle -p apps/android installDebug
```

The default preview uses `academy.rawkode.sough.compose`, with separate
storage and Keystore. For x86_64 add the corresponding Rust target below and
use `-Psough.abi=x86_64`. Open Sough Preview, add a feed, open Library, then
select an article or choose Episodes → Queue → Up Next → Play. Tap the
player title for controls. Open Settings from the bottom bar. To enable the
optional NotebookLM integration supply `-Psough.notebookProject=PROJECT`
with an authorised project and matching OAuth configuration.

Iterate with `gradle -p apps/android assembleDebug`. The buildEngine task tracks
Rust sources, lockfile, script, profile and ABI. Clean after changing toolchains.
The PR check archives the ARM64 preview debug APK and JVM test XML as
`sough-compose-debug`. The migration test APKs stay local.

## Podcast history

Open Library and choose a show. All includes cached older episodes even after
catch-up. New honours the account boundary and local played flags. Played
requires actual playback completion or an explicit mark. Browsing never
changes the checkpoint or queues episodes. Use Browse episodes on an empty
show or refresh it once to retrieve the publisher’s remaining catalogue.
The first refresh of a legacy show with a cutoff bypasses old HTTP validators.
Sough keeps the existing 1,000-item limit plus protected items. A publisher
may no longer offer older episodes that were previously evicted.

The existing Flutter Android show page exposes the same filters and keeps
folder, download and speed controls behind Show settings. Web retains its
existing screen and fetch behaviour.

## Matched upgrade rehearsal

Use Flutter 3.50.0, Python 3, a fresh offline disposable emulator, Android user
0, and the same local debug keystore throughout. Run from a committed checkout.
The script builds the actual Flutter host from a temporary git archive with
a disposable ID and a test-only Application hook for existing encrypted
preferences, voices, appearance, priority and scheduling. It checks both APKs
for matching signer, ID, native engine and increasing version codes.

```sh
rustup target add x86_64-linux-android
scripts/build-migration-pair.sh x86_64
ANDROID_SERIAL=emulator-5558 scripts/test-compose-device.sh
```

Substitute your emulator serial. The pair uses `academy.rawkode.sough.migration`
and codes 101 → 102. Never use a personal device. The harness refuses existing
test installs. It seeds synthetic records through the current Rust store, a
local WAV and a placeholder .example grant. It launches Flutter, stops it,
installs Compose with adb install -r and checks the session byte-for-byte.
Instrumentation checks both encrypted keys, voices, settings, persisted job,
subscriptions, folder, catch-up seconds, bookmark and read-later flags, queue
order, local path and position. It opens cached text, recreates the activity,
plays and pauses through Media3, then checks progress and the played archive after force-stop.
This is a test contract. Check the actual run result before relying on it.
The fixture disables automatic foreground sync and paid generation in Compose.
It cannot establish Play certificate continuity or validate a real grant.

## Upgrade and recovery

The gated candidate uses the existing ID `academy.rawkode.sough`, launcher and
service component names, disabled backup and API 28 minimum. It reopens
`filesDir/sough/sough.db`, adjacent `oauth_session.json`, Rust downloads,
`noBackupFilesDir/briefings`, `sough_briefings`, `feed_refresh`,
`article_priority` and `sough_appearance_prefs`. Tink uses the existing
`android-keystore://sough.elevenlabs` alias and per-provider associated data.
Opening the app requires no conversion, copying, deletion or key rotation.

The following target produces an **unsigned** dual-ARM release bundle only.
It requires both Rust targets and a positive previous code plus a larger
candidate code. Verify the highest code across tracks independently.

```sh
rustup target add aarch64-linux-android armv7-linux-androideabi
gradle -p apps/android -Psough.candidate=true \
  -Psough.previousVersion="$PREVIOUS" -Psough.versionCode="$NEXT" bundleRelease
```

Do not enable distribution before release review. Keep the existing Play app,
upload key and app-signing lineage. Do not change the Play workflows here.
For rollback build the retained Flutter Android host against the compatible
Rust schema with a **higher** version code and the same signing lineage.
Rehearse on the disposable ID first, including a write in Compose followed by
a read in Flutter. Never uninstall, clear storage, downgrade or recreate the key.
Stop on a schema, grant, decryption or job mismatch. Preserve the sandbox.

## Parity inventory against 41ecfbb

Each row lists the implemented surface and its outstanding acceptance checks.

| Flutter Android surface | Native implementation | Verify before switching |
| --- | --- | --- |
| App shell, Today, search and paging | Scrollable shelves, counts, unread stream, queue, loading, retry, empty and cached states | Today uses one stream instead of separate previews. Check accessibility and tablet layout |
| Library, feed detail and OPML | Feed kinds, folder membership and removal, auto-download, per-feed speed, URL and YouTube resolution, import preview and export | Large documents, duplicate and failure summaries, redirects |
| Articles, videos and saved | Cached text, original link and share, read state, next unread, bookmarks, read later, bulk age filters | Missing cached items, large lists and video launch behaviour |
| Podcasts, downloads, mini player and now playing | Rust queue, reorder and clear, downloaded playback, positions, controls, speed, chapters and sleep | Long playback, interrupted downloads, queue transitions and active item edits |
| Android Auto | Shared MediaLibraryService, browse, search, resume, trusted Mark played and paid car command | Real host and paused/playing Up Next cases from #1990 |
| Settings, OAuth and sync | Rust browser loopback with keep-alive, manual callback, cancel, sync retry, catch-up, sign-out and DID-confirmed recovery | Real OAuth, conflicts, partial resets and process loss. Existing manifest has no external app-link filter |
| Background refresh | Existing persisted JobScheduler, stale guard, shared serialisation and foreground events from #1991 | Reboot, offline retry and racing manual refresh |
| Appearance and priority | Material You and stored preset, mode and dark variant, local Nano scoring and fallback | Visual fidelity and supported Nano hardware |
| NotebookLM | Review frozen text, Google consent, create notebook and upload source, retain partial link | Project configuration, account consent and provider responses |
| Briefings | Existing keys and voices, folder review, one/two hosts, validation, paid consent, local recordings, pending Studio recovery, Auto deduplication | Provider mocks, ambiguous failure, interrupted generation, legacy files and car host |
| Upgrade | Same-ID, same-debug-signer pair, offline fixture and restart tests | Full device run, reboot, reverse upgrade and release signing review |
