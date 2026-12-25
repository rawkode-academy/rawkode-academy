# Dern migration gates

Both workflows stay active. A passing Tartan core check on #234 says nothing
about the iOS app. Keep that draft blocked until the native gate has passed
or the owner makes a separate decision about losing coverage.

## iOS build and simulator

### Before requesting a machine

The [existing Namespace request](../../projects/tartan/crates/tartan-runner-namespace/src/wire.rs)
defaults to Linux amd64, four vCPUs and 8192 MiB. The
[forge](../../projects/tartan/gitops/forge.cue) defaults to 2700 seconds.
Neither the Linux VM nor a Linux binding comparison covers this 90-minute
Mac job. Keep Linux defaults unchanged.

1. Confirm this workspace's Mac entitlement, free concurrency, region, registry
   access, supported VM lifetime, image inventory and current rates with its
   operator. These are **unverified**. The Linux quota in GitOps is insufficient
   evidence. Obtain explicit spend approval before launching even one smoke run.
2. Proposed [machine](https://namespace.so/docs/platform/instances/machines)
   for the first run is macOS on ARM64, 6 vCPUs and 14 GB, with selectors
   `macos.version=15.x,image.with=xcode-26`. Confirm that the exact Sequoia
   image has a stable Xcode 26 build, Swift 6, Python 3 and an available
   compatible iPhone runtime for the iOS 17 deployment target. The family
   includes betas. Select and record a stable build with `DEVELOPER_DIR`.
   Never silently fall back to another OS, runtime or beta.
3. At [public prices](https://namespace.so/pricing) on 25 December 2026,
   90 minutes of this shape would cost $5.40 prepaid or $8.10 overage
   ($0.06 or $0.09 per minute for compute). Confirm actual billing, startup
   and storage costs and a spending cap separately.

### Isolated smoke and acceptance

- Start with a separate manual Tartan pipeline and an authorized nonproduction
  target. Define the tasks only in CUE and execute with cuenv. The trusted
  runner must select a [native application](https://namespace.so/docs/platform/instances/macos-applications)
  (`os=macos`, `machineArch=arm64`), delivered via an immutable, verified
  Darwin package in the workspace's `nscr.io` registry. The Linux pilot
  image cannot start that application. Verify bootstrap, checkout, reporting,
  cancellation, VM teardown and a 90-minute task budget with time for cleanup.
- Fetch the exact Tartan head in a fresh workspace. Verify `git rev-parse HEAD`
  against the requested SHA. Isolate runner transport and reporting from the
  job. Give project code no signing key, Apple account, OIDC token, secrets,
  persisted checkout credentials, shared writable cache or deployment access.
  Record image identifier, package digest, `uname -sm`, `xcodebuild -version`,
  SDKs, available runtimes and `rustc -Vv` with the attempt. Install stable
  Rust and the matching device and simulator targets.
- From `projects/dern`, run [`scripts/ios.sh --test`](../../projects/dern/scripts/ios.sh).
  Check the device ARM64 and both ARM64 and x86_64 simulator slices of
  `ios/DernMobileFFI.xcframework`, the regenerated UniFFI bindings and Swift
  compilation. Run the Dern scheme on a real iPhone **simulator** with
  `CODE_SIGNING_ALLOWED=NO`. Require `git diff --exit-code HEAD -- ios/Generated`
  and an empty `git status --porcelain --untracked-files=all -- ios/Generated`.
- Start with clean DerivedData. Collect this attempt's test `.xcresult` from
  `Library/Developer/Xcode/DerivedData/*/Logs/Test` in the runner home, even
  on test failure. Read the summary with `xcrun xcresulttool`. Require the
  expected suite, the actual simulator ID and runtime, nonzero executed tests
  and no failures for a pass. Keep the sanitized result privately with a
  checksum and retention limit. A missing, stale or empty result fails the job.
- Then prove manual, pull request and main push selection, including a fork,
  unrelated changes, a failing test, binding drift, cancellation and recovery.
  Preserve per-ref supersession and the [six existing selectors](../../.github/workflows/dern-ios.yml)
  for each automatic event. They cover the workflow, Dern's Cargo.lock,
  Cargo.toml, crates, ios and scripts/ios.sh. Cover the replacement definition and runner
  inputs too. Link the exact Tartan run, SHA and evidence for each case.

## Play release

The [current publisher](../../projects/dern/scripts/publish-play.sh) accepts
`DERN_BUILD_NUMBER`, otherwise it adds 100 to the GitHub workflow number or
uses Git commit count. This continues an older Flutter sequence. The recorded
Flutter code 121 cannot establish today's high-water mark. The current
[workflow](../../.github/workflows/dern-playrelease.yml) serializes releases
without cancelling an active one. Its lock does not coordinate another writer.

1. Keep the existing writer alone until a coordinated, separately approved
   handover. Cover pushes to main with all original path filters and protected
   manual runs. Allow only reviewed main commits in the monorepo. Resolve
   the full immutable SHA and check it against checkout and release intent.
   Preserve `track` (internal, alpha, beta, production, cutover), `status`
   (auto, completed, draft) and `mode` (publish, validate-only). Existing
   defaults are internal, auto and publish. Require explicit authorization
   for the resolved operation. No pull request may obtain this identity.
2. Serialize **all** tracks, modes, retries and manual entry points for
   `academy.rawkode.dern`. Before enabling a native writer, drain in-flight
   legacy edits and verify the Play high-water from authoritative history,
   including prior uploads. Under one fenced, durable lock, reserve
   `max(verified Play high-water, highest durable reservation) + 1` in a
   transaction before building. Persist a unique allocation and release intent
   keyed by package, attempt, SHA, release name, track, mode and status. Reject
   missing or stale history, lock loss, conflicts and values beyond
   [Play's limit of 2100000000](https://developer.android.com/studio/publish/versioning).
   Never reuse an abandoned or failed allocation. Reconcile unknown outcomes
   with Play before issuing another attempt. An empty or malformed bundle
   response cannot reset an existing app to zero.
3. Require the reserved positive decimal `DERN_BUILD_NUMBER` and
   `DERN_RELEASE_NAME` equal to the full verified SHA. Keep the user-facing
   `DERN_BUILD_NAME` separate (currently `0.1.0`). Reject fallbacks, including
   `local`, commit counts and run counters. Check the Gradle wrapper, strict
   dependency verification, fresh release FFI, both ABIs and upload signer.
   Compare the final AAB manifest's package, version name and code with the
   authorized intent **before** upload. Keep the existing
   [uploader](../../projects/dern/scripts/publish-play.mjs) guard against codes
   at or below Play's highest bundle and its check of the returned code.
4. Hold exclusive write authority through edit completion. **Validate-only
   writes to Play.** It opens an edit, uploads, updates the track, validates
   and deletes the edit. It requires specific approval too. Verify cleanup on
   errors, auto status fallback and edit disposition. Keep the signed AAB
   private with its digest, exact release identity, result and retention.
   Never publish signing material, Play credentials, tokens or raw responses.
5. Rehearse concurrent requests, dropped locks, retries, uncertain commits
   and rollback offline. A rollback must still move the version code forward.
   Require approved isolated signing and store evidence, then verify the
   authorized rollout and track before retiring the GitHub workflow.

After root `cuenv sync -A`, the existing uploader tests can exercise the
upload guard and edit lifecycle with a mocked transport and ephemeral keys.
They give no evidence of current Play history, signing or a rollout.

```sh
node --test projects/dern/scripts/publish-play.test.mjs
```
