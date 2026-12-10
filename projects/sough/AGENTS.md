# AGENTS.md

Guidance for coding agents working on Sough. Read [README.md](README.md) for
the design and user workflows; this file covers how to work on it. Sough lives
in `projects/sough` of the Rawkode Academy monorepo; the root `AGENTS.md` and
`CLAUDE.md` apply too.

## What Sough is

A local-first RSS reader and podcast listener built with Flutter, Rust (`UniFFI`),
Material You, Android Auto (`MediaLibraryService`), OPML import/export, and
[atproto spaces](https://atproto.com/guides/spaces) for personal cross-device
library sync.

## Layout

A Cargo workspace (edition 2024, MSRV 1.91, resolver 3). Hexagonal: the core is
sans-IO and the remaining crates are adapters for its ports.

| Path | What it holds |
| --- | --- |
| `crates/sough-core` | Sans-IO domain model, deterministic IDs, OPML 1.0/2.0 parser & exporter, RSS/Atom/Podcast feed parser, HTML sanitiser, ports (`LocalStore`, `SpaceTransport`, `FeedFetcher`, `Clock`), and the `SoughEngine` sync & query logic. |
| `crates/sough-atproto` | ATProto OAuth (PAR, PKCE S256, ES256 DPoP), DID/handle resolution, `AtprotoSpaceTransport` for the `academy.rawkode.sough.library` personal space, and SSRF-hardened `HttpFeedFetcher`. `tests/devnet.rs` runs only with `SOUGH_DEVNET`. |
| `crates/sough-store` | Pure-Rust `TursoLibraryStore` (`sough.db`) and `0600` `SessionStore` for OAuth grants. |
| `crates/sough-mobile` | `UniFFI` client (`SoughClient`) powering Android via `sough-android` / Flutter. `unsafe_code = "deny"` confines generated FFI scaffolding. |
| `apps/flutter` | Flutter Android & Web app with Material You dynamic colours from the start, OPML import/export, podcast player, article reader, and native Android `MediaLibraryService` + ExoPlayer for Android Auto. |
| `lexicons/` | atproto lexicons for `academy.rawkode.sough.*` records and the personal `library` space type. |
| `devnet/` | Local PLC plus two PDSes with spaces (`@atproto/dev-env`, Node 24+). |
| `scripts/` | `flutter.sh`, `devnet.sh`, `publish-lexicons.sh`. |
| `env.cue` | cuenv tasks and CI pipelines (no `if` comprehensions in CUE). |

## Code conventions

- rustfmt defaults with `max_width = 100`. Lints are `clippy::pedantic`,
  `missing_docs` and `unsafe_code = "forbid"` (or `"deny"` in `sough-mobile`),
  all warnings denied in CI. Every public item needs a doc comment.
- Keep `sough-core` sans-IO. Network, disk and time go behind traits in
  `ports.rs`, with in-memory implementations for deterministic unit tests.
- Add workspace dependencies in `Cargo.toml` and use `foo.workspace = true` in crates.
- Prose in docs and comments is plain British English in short sentences.
- Conventional Commits with scope `sough` or `sough/<area>` (`sough/core`,
  `sough/atproto`, `sough/store`, `sough/mobile`, `sough/flutter`, `sough/android`).
