# Sough

Sough (Scots for a *rushing, murmuring sound*, or *news on the wind*) is a
local-first RSS reader and podcast player for Android, Android Auto, and the
web. It uses Material You dynamic theming from the start, supports OPML
1.0/2.0 import and export, and optionally syncs your feeds, folders, read/played
progress, bookmarks, playback queue, and listener preferences to a personal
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
  exposing *Up Next*, *Latest Episodes*, *Podcasts*, and *Downloaded* directly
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
      │FeedFetcher   │ │LWW Sync      │ │OAuth session │
      └──────────────┘ └──────────────┘ └──────────────┘
```

### Lexicon Records (`academy.rawkode.sough.*`)

Schemas live in [`lexicons/`](lexicons/) (NSID authority
`sough.rawkode.academy`, published via `scripts/publish-lexicons.sh`):

| Collection / Type | Key | Content |
| --- | --- | --- |
| `.library` | `library` | Personal space (`com.atproto.personalspace.policy`) holding Sough records |
| `.subscription` | `f_<hex>` | Feed URL, kind (`rss`, `podcast`, `auto`), title, folders, auto-download, speed |
| `.folder` | `d_<hex>` | Folder name, sort order, soft-delete flag |
| `.itemState` | `i_<hex>` | Read, played, bookmarked, `positionMs`, `durationMs` |
| `.queue` | `main` | Ordered Up Next podcast episode queue |
| `.preferences` | `main` | Default playback speed (millis) and skip forward/back seconds |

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
