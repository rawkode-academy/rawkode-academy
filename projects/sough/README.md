# Sough

Sough (Scots for a *rushing, murmuring sound*, or *news on the wind*) is a
local-first RSS reader and podcast player for Android, Android Auto, and the
web. It uses Material You dynamic theming from the start, supports OPML
1.0/2.0 import and export, and optionally syncs your feeds, folders, catch-up
time, saved references, playback queue, and listener preferences to a personal
[atproto space](https://atproto.com/guides/spaces).

## Features

- **Local-first library:** Add RSS, Atom, and podcast feeds immediately without
  requiring an account; sign in with an ATProto handle at any time to sync
  your library across devices via your PDS personal space
  (`at:space/<did>/academy.rawkode.sough.library/library`).
- **OPML import & export:** Preview OPML 1.0/2.0 outlines (nested folders,
  podcast hints, duplicate detection) before importing, and export your library
  back to standard OPML 2.0 XML.
- **Podcast playback & Android Auto:** Native Android `Media3` `ExoPlayer` and
  `MediaLibraryService` (`academy.rawkode.sough.SoughMediaLibraryService`)
  exposing *Up Next*, *Unplayed*, *Downloads*, and *Shows* directly
  to Android Auto, plus voice search and playback resumption.
- **Material You from the start:** Queries Android 12+ system tonal palettes
  (`system_accent1..3`, `system_neutral1..2`) on launch and resume, alongside
  curated fallback and developer themes (Sough, Catppuccin, Rosé Pine, Nord,
  Tokyo Night, Gruvbox, Dracula, Solarized, Everforest).

## Architecture

```text
           ┌───────── apps/flutter (Material You UI · Android Auto Media3) ─────────┐
           └───────────────────┬───────────────────────────────┬────────────────────┘
                               │                               │
                    MethodChannel / EventChannel       Android MediaLibraryService
                               │                       (ExoPlayer + Car Browse)
                    ┌──────────▼──────────┐                    │
                    │    sough-mobile     │◄───────────────────┘
                    │ UniFFI `SoughClient`│
                    └──────────┬──────────┘
              ┌────────────────┼────────────────┐
              ▼                ▼                ▼
      ┌──────────────┐ ┌──────────────┐ ┌──────────────┐
      │sough-atproto │ │  sough-core  │ │ sough-store  │
      │OAuth DPoP,   │◄┤Sans-IO OPML, │─►│Turso SQLite  │
      │Spaces, HTTP  │ │RSS/Atom/Pod, │ │(pure-Rust) + │
      │FeedFetcher   │ │Outbox sync      │ │OAuth session │
      └──────────────┘ └──────────────┘ └──────────────┘
```

### Lexicon Records (`academy.rawkode.sough.*`)

Schemas live in [`lexicons/`](lexicons/) (NSID authority
`sough.rawkode.academy`, published via `scripts/publish-lexicons.sh`):

| Collection / Type | Key | Content |
| --- | --- | --- |
| `.library` | `library` | Personal space (`com.atproto.personalspace.policy`) holding Sough records |
| `.subscription` | `f_<hex>` | Feed URL, kind (`rss`, `podcast`, `auto`), title, folders, auto-download, speed |
| `.folder` | `d_<hex>` | Folder name and sort order |
| `.catchup` | `main` | Inclusive `caughtUpThrough` timestamp in UTC |
| `.savedItem` | `i_<hex>` | Feed ID, item GUID, title, optional link, bookmark and Read Later flags |
| `.itemState` | `i_<hex>` | Legacy bookmark migration only |
| `.queue` | `main` | Ordered Up Next podcast episode queue |
| `.preferences` | `main` | Default playback speed (millis) and skip forward/back seconds |

## Catch up and save

**Catch up to now** on Today or Articles applies to all feeds and podcasts.
It sets one inclusive UTC boundary. Reading, listening, refreshing and syncing
leave it alone. A complete first pull restores an existing boundary. If none
exists, choose **From now**, **24 hours**, **7 days** or **Pick a date**.
A picked date starts at local midnight. Dismissing leaves the choice unset.

A bookmark and Read Later are independent reasons for keeping a reference.
Saved includes both articles and episodes, even after unsubscribe. A device
can open a cached copy or try the publisher link. The PDS holds neither
article bodies nor audio. A publisher may stop serving an item. An old
bookmark without local metadata may have only its original identifier.

Feed servers can still return full documents. Sough filters by publication
time before caching, ignoring Atom edit times. For undated items the first
local observation provides a stable fallback which can differ across devices.
Refresh keeps up to 1,000 ordinary entries per feed, drops caught-up entries
older than 24 hours and protects saves, Up Next, downloads and active playback.
Local resume positions and first-seen identifiers can outlive the cached body.
The cache policy does not expire deliberate saves.

## Audio briefings on Android

In **Settings → Audio briefings**, add an ElevenLabs API key with Studio
access. A paid plan and credits are required. Sough protects the key with
Google Tink and Android Keystore. Replace or remove it in the same place.

In **Articles**, tap the voice icon. Choose all unread articles or a folder,
one host (bulletin) or two (conversation), and optional instructions. Check
the count before you choose **Send and generate**. This sends cached titles,
article text or summaries, and your instructions to [ElevenLabs
Studio](https://elevenlabs.io/docs/api-reference/studio/create-podcast).
It can include private content. Sough does not send feed URLs as sources.
The local 100,000-character budget is shared across articles; Sough tells
you how many are shortened. For more than 781 articles, pick a smaller folder.

Return to **Audio briefings** to resume a pending project or play and delete
downloaded episodes. A resume checks the existing Studio project rather than
paying for another one. If submission is interrupted before an ID comes back,
check Studio before trying again. Removing a local episode or forgetting a
project does not delete it from ElevenLabs or cancel charges.

Audio stays in private app storage, with a 64 MiB limit per episode. These
briefings never enter your synced Up Next queue. Generating or playing one
does not mark articles read or change the catch-up time.

### Android Auto (on demand only)

While parked, save your key and separately enable **Generate from Android Auto**
in Settings. A key alone does not opt you in. Each new request sends all
unread article titles and cached text (including private content) to ElevenLabs
for a one-host briefing. It costs credits and leaves a Studio project on the
provider, even after local deletion. Studio does not offer zero retention.

On Android Auto hosts supporting custom browse actions, use **Up Next → Audio
briefings** and tap the **Generate all unread · paid** action on that row.
Opening the folder, reconnecting and playing audio never generate a briefing.
Hosts without browse actions can only play completed briefings. Reopen Up Next
to check status if your display caches it. Open Audio briefings and select a
completed recording to play it. Playback never starts automatically.

A car request can run without opening Sough on the phone. If Android stops
the process, tap again to resume an existing car project. Phone projects must
be resumed on the phone. A repeat tap with unchanged input does not resubmit,
even when the provider never returned an ID. In that case check Studio when
parked before deciding whether to retry manually on the phone.

## Reset a failed sync from Android

Keep other devices offline until the rebuild finishes. Older clients can
republish stale records, and other devices can interpret missing records as
deletions. Only the device performing the reset pauses automatically.

1. Open **Settings → ATProto personal space → Clear remote records**. Check
   the account and confirm **Delete remote records**. This removes live Sough
   subscriptions, folders, saves, catch-up, queue, preferences and legacy item
   state in that account's personal Sough space. Remote-only data is lost.
   The space itself and other applications' records are left alone.
2. The device retains its library, downloads, playback positions and pending
   changes. Sync stays paused across restarts and reconnects. If deletion
   fails, use **Retry clearing remote records**. You can keep using the
   local library while paused.
3. When ready, choose **Rebuild from this device** and confirm **Rebuild and
   resume**. Sough uploads the current durable library, including changes
   made while paused. It verifies the result before retiring pending changes
   and resuming sync. If another writer added conflicting data, inspect the
   other devices before deciding whether to clear again.

## Migration and release gates

Keep this change out of Play until the following checks are resolved.
Merging to main can trigger the Play workflow.

1. **Prevent legacy writes server-side.** On the disposable Spaces PDS, the
   client from commit `9946ef1` restored a deleted subscription with an empty
   outbox. Reject legacy grants and prevent old clients from obtaining
   equivalent write access before cutover. Repeat the reconnect test with
   a previously authorised build. The new client's scope check only protects
   the new client. Users with old grants must reconnect for the new collections.
2. **Resolve concurrent advances.** Fixed-key create rejects a duplicate.
   The checked `putRecord` API has no expected revision. Two writers read
   9000, then wrote 9900 and 9500 in that order. The PDS ended at 9500 while
   the first device retained 9900. A fresh device could therefore go backwards.
   Require server-side conditional writes or serialisation for shared
   monotonicity. Similar races remain possible between a concurrent edit and
   deletion after the last complete listing. Revision checks during pagination
   only protect the pull.
3. **Migrate under the write barrier.** Quiesce other writers. Run
   `sync::cleanup_inventory` for a read-only inventory by collection in the
   expected personal space. Migrate bookmarks with a normal sync and repeat
   the inventory. Stop on any blocked bookmark, missing repo, incomplete pull,
   clock error or authorisation failure. A mixed legacy record needs a
   verified matching bookmark under the deterministic saved key. Local
   migration markers are per installation. A fresh installation can reimport
   a removed bookmark while the obsolete source survives. Finish verified
   cleanup before allowing normal multi-device edits.
4. **Keep cleanup isolated.** The selective legacy cleanup executor lives in the
   disposable integration test. Run `scripts/devnet.sh` with Node 24.
   The test targets an empty localhost test account, migrates and verifies
   mixed records, deletes only inventoried legacy item states and old folder
   or subscription tombstones, and checks a repeat inventory. Preserve queue,
   preferences, saves and catch-up. Production cleanup requires a separate
   reviewed operation after the preceding gates. Hard deletion removes the
   live record. Logs, backups and exported copies may persist.
5. **Verify on devices.** With two Android installations on a disposable
   account, check offline retries, the lookback dialog and silent restore.
   Play, pause, mark played and replay on phone and Android Auto. Verify
   device-local resume, unchanged account boundary and no item-state writes.
   Check that automatic transitions and completion remove only consumed
   Up Next entries, and that reorder, clear and skip defaults reach the other
   device. Recheck after restarting the playback service.

## Build & Test

### Rust Workspace

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

### Flutter, Android APK & App Bundle

```sh
scripts/flutter.sh all                        # analyze, flutter test, web CSP bundle
scripts/flutter.sh apk                        # Android debug APK (stub bridge + Media3/Auto)
scripts/flutter.sh apk --with-rust-android    # Android APK bundling sough-mobile UniFFI
scripts/flutter.sh aab --with-rust-android    # Android App Bundle (.aab) with Rust UniFFI
```

### CI (`cuenv`) & Google Play Publishing

GitHub Actions workflows in `.github/workflows/sough-*.yml` are generated from
[`env.cue`](env.cue) via `cuenv sync -A` from the repository root:

- `pullRequest` / `default` / `devnet` / `advisories`: Rust formatting, Clippy, tests, devnet integration, and `cargo-deny`.
- `flutter`: Runs `scripts/flutter.sh all` (analyze, widget tests, Web bundle) and builds `arm64-v8a` release APKs with bundled `sough-mobile` UniFFI bindings.
- `playRelease`: Runs on pushes to `main` (touching Sough mobile/Rust paths) and via `workflow_dispatch` (track/status choice inputs). Signs a multi-ABI (`arm64-v8a`, `armeabi-v7a`) `.aab` and uploads it via [`scripts/publish-play.mjs`](scripts/publish-play.mjs).

To enable automated Google Play uploads:

1. Store these secrets in Infisical at `/projects/sough` (`production` environment, resolved via GitHub OIDC):
   - `ANDROID_UPLOAD_KEYSTORE_BASE64`
   - `ANDROID_UPLOAD_KEYSTORE_PASSWORD`
   - `ANDROID_UPLOAD_KEY_ALIAS`
   - `ANDROID_UPLOAD_KEY_PASSWORD`
   - `GOOGLE_PLAY_SERVICE_ACCOUNT_JSON`
2. In Google Play Console, create `academy.rawkode.sough`, opt into **Play App Signing**, complete the **Android Auto** declaration, upload the initial `.aab` once manually, and grant the service account **Release to testing tracks** permission.

### ATProto Devnet Integration

```sh
scripts/devnet.sh
```

## Licence

Sough is licensed under the GNU Affero General Public License v3.0 or later.
See [LICENSE](LICENSE).
