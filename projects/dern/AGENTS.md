# AGENTS.md

Guidance for coding agents working on Dern. Read [README.md](README.md) for
the design, the trust model and the CLI; this file covers how to work on it.
Dern lives in `projects/dern` of the Rawkode Academy monorepo; the root
`AGENTS.md` and `CLAUDE.md` apply too.

## What Dern is

A prototype, post-quantum, end-to-end encrypted password and secrets manager
that uses atproto spaces for identity, sharing and sync. Item types and
environments are CUE, evaluated purely in memory with rscue (pure Rust). It is a security
product: treat every change to crypto, records, membership, rotation,
pairing or `view::build` as security-sensitive.

## Layout

A Cargo workspace (edition 2024, MSRV 1.100, resolver 3). Hexagonal: the core
is sans-IO and the other crates are adapters for its ports.

| Path | What it holds |
| --- | --- |
| `crates/dern-core` | Domain model, crypto, records, state machines (`pairing`, `rotation`, `device`), ports (`ports.rs`, in-memory adapters in `ports/memory.rs`), the `Engine` and `view::build`. No IO. Scenario tests in `src/engine/tests.rs`, property tests in `tests/properties.rs`. |
| `crates/dern-atproto` | PDS sessions (OAuth with DPoP in `oauth.rs`; account password for the devnet), DID resolution, spaces transport (`Directory`, `Publisher`, `VaultTransport`). `tests/devnet.rs` runs only with `DERN_DEVNET`. |
| `crates/dern-store` | The keyring, sealed by a passphrase or a device key (the Android Keystore), and the Turso `TrustStore`. |
| `crates/dern-pairing` | Pairing tickets, `PairingChannel` (a mailbox on the PDS, or in memory), the pairing drivers and the short-code introduction driver (`drive_introduction`). |
| `crates/dern-cue` | CUE `Evaluator` (`unsafe_code = "forbid"`) on [rscue](https://github.com/rawkode/rscue), a pure-Rust CUE evaluator pinned to a git rev. `src/backend.rs` feeds it a read-only, wiped-on-drop in-memory file system (no disk, no registry) and adds the timeout and output budgets rscue lacks. Also core types and the pull/push working copy. `src/golden_tests.rs` checks rscue against outputs captured from the Go evaluator it replaced (`tests/fixtures/bridge_golden.json`). |
| `crates/dern-mobile` | The client behind the Android app, bound with UniFFI (`DernClient`). Evaluates items with `dern-cue`, compiled in like any other Rust dependency. Allowed generated unsafe code only in UniFFI's scaffolding (`unsafe_code = "deny"`). |
| `crates/dern-session` | Security policy every client shares, sans-IO: the boot clock, session deadlines and lock reasons, the lock generation, the wrong-secret limiter, clipboard policy, re-auth tickets, secret-field, file-name, website-icon and autofill rules, and the trusted browsers. `docs/client-conformance.md` lists the protections it backs. |
| `crates/dern-desktop-core` | The desktop backend with no UI types: `DesktopBackend` (`backend.rs`), its DTOs (`state.rs`), the `dispatch_*` command functions (`commands.rs`), the session timer and OS lock watcher, the wrong-secret limiter (`attempts.rs`) and the sensitive clipboard (`clipboard.rs`), all on `dern-session`'s policy. `apps/desktop/src-tauri` only wraps it in Tauri commands; the agent hosts it for GPUI. Tests in `tests/desktop_backend.rs`. |
| `crates/dern-cli` | The `dern` binary (package name `dern`); one module per command group in `src/commands/`. |
| `apps/android` | A plain Gradle build (wrapper committed). Its `:platform` library holds the reusable Android Kotlin: the application, auto-lock, clipboard, Keystore (the device key and the presence key), OAuth keep-alive, recovery, autofill and the credential provider, with their manifest entries, resources, ProGuard rules and JVM tests. `scripts/android.sh` builds `dern-mobile` and its Kotlin bindings into it, and the host library and `enrolled_keyring` example that `:core:data`'s Robolectric tests load and unlock offline (`--bindings-only` builds just those, without an NDK). `DernApplication` lets Rust own the session (a `withSession` client; every lock reaches Kotlin through the `LockListener`, which bumps `lockEpoch` and then runs the `LockHooks` stages; Kotlin only reports lifecycle, screen-off and the `next_wake_boot_secs` alarm). `:core:data` is the native app's `DernRepository`: every call off the main thread, user-safe `DernFailure`s, the post-operation hooks and the lock-epoch guard, plus `ProtectionProvider` (new and unlock protections, and a Rust re-authentication ticket for every gated call, made from a presence-key signature behind a fresh prompt or a passphrase Rust checks: the device key never authorises a gated call, keys and tickets are zeroed and passphrases wiped after use) and `SessionPolicySettings` (the idle timeout and the opt-in "Keep unlocked briefly in background", Rust's background grace, off by default and never longer than the idle timeout: tightened at once, loosened only with a `LOOSEN_POLICY` ticket), `SensitiveClipboard` (the only copy API: Rust's WP-C3 copies through `DernClipboard`, which the client registers as Rust's `ClipboardSink`; the countdown is Rust's TTL), `PreferencesStore` (`dern_appearance_prefs` under the Flutter build's keys; the Flutter build's `showWebsiteIconsOptIn` is not moved into the keyring, so icons start off after the upgrade, S17) and `WebsiteIcons` (Rust's `website_icon` only while the sealed opt-in is on, decoded icons in memory and dropped on every lock) and `SponsorSessions` (adding a device: an `AddDevice` ticket first, then Rust's `add_device`; cancelled by a lock hook, and an approval after the epoch moves is refused). `:app` is the native app, wiring the repository to `:platform` through the adapters in `academy.rawkode.dern.adapters` and `AppContainer`; its `MainActivity` hardens the window and hosts the Compose root in `academy.rawkode.dern.root`: `RootViewModel` picks the onboarding, lock or unlocked graph and owns the `SessionHolder` (the session's ViewModel store and back stack, cleared on every lock and account switch), behind the privacy shield. `:core:security` is plain Kotlin (secret input buffers); `:core:ui` is the Compose design system and its secure primitives (secret text fields, `SecretValueText`, the `Dern*` dialog, sheet and menu wrappers, the re-authentication and risk acknowledgement dialogs, and what every screen is drawn with: the `DernIcons` set, `ItemIcon`, the grouped rows in `components` and `ScreenBar`, which names the shell's app bar; `:platform`'s autofill sheets, which are plain views, take its typeface and tile colours); `:lint-rules` holds the custom Lint checks every Android module runs in `lintDebug`. The `:feature:*` modules are the app's screens, each depending only on the `:core:*` modules and drawn by `:app` (the unlocked ones through `FeatureRouteScreen`): `:feature:onboarding` is Welcome, Create, Pair and Recover (a passphrase or Keystore device key, the entry to the PDS purge sheet, the pairing ticket and SAS dialogs that only Reject or Codes match close; a pasted `dernpair:` ticket never prints); `:feature:lock` is the lock screen (passphrase or device-key unlock through `ProtectionProvider`, Rust's wrong-secret and backoff messages shown as Rust words them, no sign-in action), reached by `:app` through `ProtectionUnlockSource`; `:feature:vaults` is the vaults home (local-first vaults, favourites, the contact card, the outbox count (the "Sync N" badge and Refresh are the shell's, in the app bar on every top-level tab), the in-memory search over `searchItems("")`), the item lists with their filters and Trash, the create and join vault dialogs (join shows the owner's fingerprint before anything joins), and the item detail (field secrecy from Rust's `is_secret_field` through `:core:data`'s `FieldSecrecy`, an unknown key secret; tiered fields, the rotation warning, the warning on an `#SshKey` item that Rust's `check_ssh_key` finds is no keypair with a confirmed one-step "Generate a new key" saved through the outbox, live TOTP codes from `totp_now` on a 1 s ticker while started; every secret, custom field and TOTP copy sensitive, URL copies public; the history whose secret changes show only `[concealed value changed]` and whose restore asks first; attachments added from a picked file of at most 50 MB or secret text, and saved only after a confirmation to a local-only picked document; favourite, archive, trash and the contact card actions), and the item editor (CUE types from `item_types`, field secrecy asked of Rust before any value exists, every secret, `#Env` value, custom value and the notes in a `SecretTextField` held by the view model and never in saved state, "Generate" in Rust with the generator's saved options, the one-step `ssh-ed25519` or post-quantum `ssh-mldsa44-ed25519` keypair from `generate_ssh_key`, URL bindings with a match mode including `androidapp://`, custom sections, tags, favourite and archive; a save is `queueOfflineWrite`, so the repository schedules the sync and clears the login index, and the shell shows "Saved on this device. Sync pending"; leaving with changes, by back, Cancel, the app bar or a tab (`LeaveGuards` in `:core:ui`), asks first, a lock never does); its view models drop everything on the first lock epoch change; `:feature:watchtower` is the Watchtower audit (Rust's `run_watchtower_audit`, the sealed breach-check opt-in, off by default, severity filters and dismissals); `:feature:generator` is the generator tab, every value generated and measured in Rust (`generate_secret`, `generate_ssh_key` with the post-quantum `ssh-mldsa44-ed25519`, `measure_secret_strength`), with the Flutter build's saved defaults and the masked history; `:feature:settings` is the Settings hub, Appearance (the website-icons opt-in, off by default) and Account & Security (accounts, Rust's idle timeout, a longer one only after re-authentication, keyring protection changes, Rust's clipboard expiry, Lock now, the trust anchor, screenshots allowed until the next lock); `:feature:passkeys` is the Passkeys screen (list, create, delete with a `DELETE_PASSKEY` ticket, the CXF export written only to a picked document after the risk box and a ticket, and the CXF import) and Received passkeys (`PasskeyTransfers`, process-scoped because the other app covers Dern as it sends them: Rust holds them, for ten minutes after a lock, until the user has chosen a vault for each); `:feature:transfer` is Import & Backup (imports from a picked file of at most 50 MB or pasted text with a dry run first, the `.dern-backup` saved to and restored from a file, and the plaintext export, all written to a document picked before re-authentication, deleted on a lock or failure, and never shown); `:feature:devices` is Devices & Sync (recovery passkeys, devices and revoke, add device with Rust's QR matrix, outbox, conflicts and members, every destructive action behind a confirmation); `:feature:recovery` is Recovery shares, opened from Settings (Shamir M-of-N split and combine in Rust, shares masked, shown as Rust QR codes and copied as secrets, everything dropped on lock); `:feature:purge` is the PDS purge, a sheet on the welcome screen (a PDS sign-in, closing it cancels the sign-in) and a page from the Danger Zone (a `PURGE` ticket), both disabled until the typed DID matches exactly; the purge runs in `MainActivity`'s `PurgeSummaryHolder`, outside the session it ends, and its counts-only summary shows above the next root until dismissed. |
| `lexicons/` | atproto lexicons for `academy.rawkode.dern.*` records and the vault space type. Keep in sync with `dern-core` record types; republish with `scripts/publish-lexicons.sh` when they change. |
| `specs/` | Quint models of membership, pairing, teammate introductions, identity spaces and rollback, each with an attacker. |
| `fuzz/` | `cargo-fuzz` targets: `parsers`, `pairing`, `introduction`, `bundle`, `view`, `items`, `cert`, `identity`, `store`, `atproto`, `session`. |
| `devnet/` | Local PLC plus two PDSes with spaces (`@atproto/dev-env`, Node 24+). |
| `scripts/` | `quint.sh` (model checks), `fuzz.sh` (every fuzz target), `devnet.sh` (devnet tests, walkthrough and OAuth check), `e2e.sh` (CLI walkthrough on a running devnet, password sign-in) and `oauth-e2e.mjs` (OAuth sign-in on a running devnet, approved with Playwright). |
| `env.cue` | cuenv tasks and CI pipelines. The workflows in the repository's `.github/workflows/dern-*.yml` are generated from it. |

## Build, test and check

Building needs only a Rust toolchain (1.100 or newer, which rscue requires).
`flake.nix` gives a shell with fenix's stable Rust and Node, and
`nix build .#dern` builds the `dern` binary with the same toolchain. cuenv
enters that shell for every task.

rscue is a git dependency pinned by `rev` in `Cargo.toml`; `deny.toml` allows
its repository. When that rev changes, set `cargoLock.outputHashes` in
`flake.nix` to `lib.fakeHash`, run `nix build .#dern` and copy in the hash Nix
reports.

CI runs the cuenv pipelines in `env.cue`: `pullRequest` and `default` run
`fmt`, `clippy`, `test`, `deny`, `desktopTauriDeny`, `quint`, `build`,
`iosBindings`, `desktopTauri` and `desktopTauriShell`; `devnet`, `fuzz` and
`android` run as their own jobs; the hand-written `dern-ios` workflow runs
`scripts/ios.sh --test` (`xcodebuild test` on a simulator)
on GitHub's macOS runners; `advisories` runs `deny` and
`desktopTauriDeny` daily. `iosBindings` fails when `ios/Generated` differs
from what `scripts/ios.sh --bindings-only` generates, so commit the
regenerated bindings with any change to a `dern-mobile` export.
`desktopTauri` lints and tests the Tauri command layer in
`apps/desktop/src-tauri`, which is its own workspace, without the
`tauri-desktop` feature; `desktopTauriShell` repeats it with the feature in
the flake's Linux `tauri` shell, which adds WebKitGTK (`nix develop .#tauri`).
The backend they wrap, `crates/dern-desktop-core`, is tested by `test`.
`android` checks the Play signing pin and that
`docs/android-conformance.md` maps every conformance row to tests that exist
(`scripts/android-conformance.test.mjs`), tests the release bundle check and
the Play uploader, builds `dern-mobile` for `arm64-v8a` and runs `./gradlew
testDebugUnitTest :core:security:test :lint-rules:test lintDebug` in
`apps/android`, which includes `:app`'s `SecurityConformanceTest` (one test
per S row, over the real core).
`androidDevices` runs nightly: from the emulator shell
(`nix develop .#android-emulator`, x86_64 only, with the API 35 4 KB and
16 KB system images) it builds `dern-mobile` for `x86_64` and runs
`DeviceSecurityTest` (`app/src/androidTest`) on each Gradle managed device
by itself (`./gradlew pixelApi35DebugAndroidTest` and
`pixelApi35SixteenKilobytePagesDebugAndroidTest`, each with
`-Pandroid.testInstrumentationRunnerArguments.expectedPageSize=4096` or
`16384`, which the test requires); a new protection that
only a device can show gets a test there and a row in the conformance map.
`playRelease` runs on every push to `main` that touches the app and by
hand. It builds the native app with `:app:bundleRelease`, checks it with
`scripts/android-verify-bundle.sh` (the expected signer comes from the upload
keystore) and publishes it to the internal testing track; a manual run picks the track
and status, or `mode: validate-only` to validate a Play edit without
committing.
The `android`, `androidDevices` and `playRelease` jobs first check the
committed Gradle wrapper jar against Gradle's published checksums.
Run the first three before every commit:

```sh
cuenv task fmt        # cargo fmt --all --check
cuenv task clippy     # cargo clippy --workspace --all-targets -- -D warnings
cuenv task test       # cargo test --workspace
```

When the change touches the protocols or parsers, also run the relevant
slower layers:

```sh
cuenv task quint                       # scripts/quint.sh 10000, with Quint from npm
scripts/fuzz.sh 120 view               # or parsers, pairing, bundle, items; all by default
```

`fuzz.sh` runs on the stable toolchain with `RUSTC_BOOTSTRAP=1` and without
the address sanitizer, which stable rustc can't link. Dern forbids unsafe
code, so coverage-guided fuzzing still catches panics and logic errors.

Devnet integration and the end-to-end CLI walkthrough:

```sh
cuenv task devnet     # scripts/devnet.sh: starts a devnet, runs all three, restarts it before the walkthrough
```

Or by hand:

```sh
(cd devnet && npm install && npm start) &      # writes devnet/devnet.json
DERN_DEVNET=$PWD/devnet/devnet.json cargo test -p dern-atproto --test devnet -- --nocapture
cargo build -p dern && scripts/e2e.sh devnet/devnet.json
node scripts/oauth-e2e.mjs devnet/devnet.json   # OAuth sign-in in a headless browser
```

`e2e.sh` needs `jq` and a fresh devnet. `oauth-e2e.mjs` uses the devnet's
`dave` account, which only ever signs in with OAuth. It drives a Chromium:
`DERN_CHROMIUM`, else `chromium` or `google-chrome` on `PATH` (`devnet.sh`
looks), else one from `npx playwright install chromium`. The devnet uses npm and its own
`node_modules`; it is left out of the repository's Bun workspace.

## Code conventions

- rustfmt defaults with `max_width = 100`. Lints are `clippy::pedantic`,
  `missing_docs` and `unsafe_code = "forbid"`, all warnings denied in CI.
  Every public item needs a doc comment. Don't add `#[allow]` without a
  comment saying why.
- Security policy that clients share goes in `dern-session`, never only in
  a client. A change to a protection updates `docs/client-conformance.md`;
  removing or weakening one also updates `docs/security-design.md`.
- Keep `dern-core` sans-IO. Network, disk and time go behind a trait in
  `ports.rs`, with an in-memory implementation for tests.
- Multi-step protocols are pure `StateMachine`s that return effects for a
  driver to run. Test them without IO.
- Everything a PDS returns is untrusted. New record kinds or acceptance rules
  go through `view::build` and get a scenario test with a malicious network,
  plus a property test or fuzz coverage for any parser.
- When changing a modelled protocol, update the matching Quint spec and keep
  its must-fail check failing.
- Add workspace dependencies in the root `Cargo.toml` and use
  `foo.workspace = true` in crates.
- The pre-1.0 post-quantum crates (`ml-dsa`, `x-wing` and the `ml-kem`
  inside it) are pinned with `=`. Bump them only by editing the pin, and
  only if `crates/dern-core/tests/kat.rs` still passes unchanged: a changed
  known answer means existing envelopes or recovery kits may stop opening.
- `deny.toml` configures `cargo deny check advisories sources licenses`,
  which CI runs on every pull request, on `main` and daily. Justify any `ignore` entry.
- Prose in docs and comments is plain British English in short sentences.
  Update README.md when behaviour, the trust model or the CLI changes.

## Commits

- Conventional Commits. Types in use: `feat`, `fix`, `test`, `ci`, `docs`,
  `chore`. The scope is `dern/` plus the crate without its `dern-` prefix
  (`dern/core`, `dern/cli`, `dern/atproto`, `dern/store`, `dern/pairing`,
  `dern/cue`, `dern/mobile`; `dern/android` for the app), or `dern` alone. Mark breaking changes with `!`.
- Subject in the imperative, lower case, no trailing full stop. Bodies, when
  needed, explain what changed and why, in prose or short bullets.
- One logical change per commit.
- No AI co-author or attribution trailers in commits or pull requests.
- The repo uses git (there is no `.jj`). History from before the move, in
  rawkode/dern, is kept: its pull request numbers read `rawkode/dern#N`.
