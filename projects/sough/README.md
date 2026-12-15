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
- **Discover feeds:** On Today, Episodes or Library, tap the search icon to
  browse suggested Linux and cloud-native sources. Tap a source for up to six
  recent stories, then **Subscribe** to add it. Previews fetch directly from
  the publisher and do not change your library or sync to your PDS.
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

The Android app is native Kotlin and Compose over the same Rust engine; see [apps/android](apps/android/README.md). There is no Flutter app.

## Architecture

```text
           ┌───── apps/android (Compose UI · Android Auto Media3) ─────┐
           └──────────────────────────┬────────────────────────────────┘
                                      │ UniFFI (Kotlin)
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

## Export unread articles on Android

In **Articles**, tap the book icon to preview the exact text locally. This
uses the first 50 unread articles across all feeds, regardless of search,
folder or filter. It skips entries that do not fit the 900,000-byte budget.
It uses cached titles and plain text (or summaries), omitting URL fields,
feed configuration and HTML. Review the text for private material.

**Upload to Google** requests Google access and creates a fresh *Sough unread
articles* notebook with one plain text source. Google may still be processing
it when you open NotebookLM. Check there before repeating a failed export,
as a notebook may already exist. Export does not mark items read or write
to the PDS.

### Enable upload for a configured build

By default only the local preview is available. The
[Gemini Notebook API preview](https://developers.google.com/notebook/docs)
supports personal Google accounts only. For a controlled test build:

#### Provision the quota project

From the repository root, run `cuenv sync -A` to install the pinned Google
provider. In `projects/sough/infrastructure.cue`, check that the proposed
`_notebookProject` ID is available before the first apply. Changing it later
requires replacement. The project has deletion protection. For an existing
project, import it into cuenv state before applying.

Supply Google Application Default Credentials with permission to create the
project, enable services and manage its IAM policy. The operator also needs
access to the repository's Infisical-backed R2 state credentials.
If your organisation requires a parent folder or billing account, set
`folder_id` or `billing_account` on the project configuration before planning.

The tester list starts empty. Keep the complete list in the operator's
gitignored `projects/sough/local.cue`, using stable labels, for example

```cue
package cuenv

_notebookTesters: {
    reviewer: "tester@example.org"
}
```

Run `cuenv infra plan -p projects/sough` and review the project,
`notebook.googleapis.com` enablement and individual
`roles/serviceusage.serviceUsageConsumer` grants. Omitting a previously
managed tester removes their grant on apply. Run
`cuenv infra apply -p projects/sough` only after reviewing the plan.
Use the same operator configuration each time. CI does not apply this stack.

#### Register OAuth and enable builds

1. Configure Google Auth Platform branding, External audience, test users
   and Data Access with `https://www.googleapis.com/auth/notebook` (read
   and write). Complete applicable OAuth verification before distribution.
2. Register an [Android OAuth client](https://developer.android.com/identity/authorization)
   for `academy.rawkode.sough` with the installed build's signing certificate
   SHA-1. Register debug and Play App Signing certificates separately.
   Google Play services resolves the client from this identity. No client
   secret, API key or refresh token belongs in Sough.
3. For a controlled test, from this directory run
   `gradle -p apps/android -Psough.notebookProject=my-project-id assembleDebug`
   using the provisioned project ID. Verify consent and quota access before
   enabling distribution. When ready, change `_notebookBuild` from `"preview"`
   to `"configured"` in `infrastructure.cue` and regenerate workflows with
   `cuenv sync ci -p projects/sough` from the repository root. The Play build
   then receives the project ID from the same CUE setting
   (`SOUGH_NOTEBOOK_PROJECT`). Leave it unset for public builds until OAuth
   and quota access are verified.

## Audio briefings on Android

In **Settings → Audio briefings** save separate Google Gemini API and
ElevenLabs keys with speech access and **Voices → Read**. Android Keystore
protects both on this device.
There is no Studio requirement for new recordings. The optional legacy
Studio check is not a speech permission test.

In **Settings → Audio briefings → Briefing voices**, use **Test A** for solo
or Android Auto, or **Test both** for a conversation. Sough defaults to
[Eldrin and Alicia](https://elevenlabs.io/docs/help-center/product/voices/my-voices/what-are-default-voices).
To change them, paste voice IDs from your ElevenLabs My Voices, test and save.
Saving turns off car generation until you explicitly enable it again.

Before new generation, the saved key must see every selected ID in a
[read-only lookup](https://elevenlabs.io/docs/api-reference/voices/search).
No articles are sent during this check, and no Gemini or speech request
follows a failed lookup. Visibility does not guarantee synthesis access.
There is no automatic substitution or paid retry. If an earlier build left
a failed request marker, check usage before manually clearing it.

In **Articles → Audio briefings**, choose all unread articles or a folder,
one or two hosts and optional instructions. Review before sending. No
background generation. Both providers can charge and retain data. Check
their terms before including private feeds.

1. Sough sends cached titles, text (or summaries) and preferences to
   [Gemini 3.6 Flash](https://ai.google.dev/gemini-api/docs/models/gemini-3.6-flash).
   The 100,000-character budget is shared across all articles, with a
   shortening count and a hard stop above 781 articles. Podcasts are excluded.
2. Gemini selects highlights. Sough requires structured turns, valid speakers
   and a matching source excerpt for each turn. This is not factual verification.
3. Only the spoken lines, verified voice IDs and synthesis options go to
   [ElevenLabs Text to Dialogue](https://elevenlabs.io/docs/api-reference/text-to-dialogue/convert).
   A script may contain private details. The 2,000-character ceiling keeps
   the entire briefing in one request. No stitching or automatic retries.
4. Select the downloaded MP3 in **Audio briefings** to play. Sough stores
   completed audio privately (64 MiB cap), not in PDS or Up Next. Generation
   and playback do not change unread state or catch-up time.

Old recordings remain playable. A saved Studio project can still be resumed
by ID without recreating it. New jobs have no resumable project ID. After
an interruption check both providers’ usage before clearing the local
request marker. Generating again can cost money. Local deletion does not
cancel charges or remove provider records.

### Android Auto (on demand only)

While parked, enable **Generate from Android Auto** after setting both keys.
Old Studio opt-ins do not transfer. Changing either key disables the feature.
On compatible hosts tap **Generate all unread · paid** on the **Up Next →
Audio briefings** row for a one-host digest. Opening a folder, connecting
or playing never triggers generation. Select the finished recording to play.
An unchanged request is suppressed; an interrupted dialogue requires review
on the phone when parked. Displays without custom browse actions can only
play completed recordings.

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

### Android

```sh
scripts/check-compose.sh                      # Rust fixture, JVM tests and screenshots, debug APK
gradle -p apps/android assembleDebug          # side-by-side preview (academy.rawkode.sough.compose)
```

The Play bundle is built by `scripts/publish-play.sh` with `-Psough.release=true`.

### CI (`cuenv`) & Google Play Publishing

GitHub Actions workflows in `.github/workflows/sough-*.yml` are generated from
[`env.cue`](env.cue) via `cuenv sync -A` from the repository root:

- `pullRequest` / `default` / `devnet` / `advisories`: Rust formatting, Clippy, tests, devnet integration, and `cargo-deny`.
- `compose`: On pull requests, runs the Rust fixture and JVM tests, renders screenshots with Robolectric and builds the debug APK.
- `playRelease`: Runs on pushes to `main` (touching Sough mobile/Rust paths) and via `workflow_dispatch` (track/status choice inputs). Builds the Compose app, signs a multi-ABI (`arm64-v8a`, `armeabi-v7a`) `.aab` and uploads (to the internal testing track by default) it via [`scripts/publish-play.mjs`](scripts/publish-play.mjs).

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
