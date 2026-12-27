# Dern and Sough after #255

On 26 December 2026 I checked the two new repositories through Tartan.
The move at `ccc328b19ce73ab860cd0f87138a5f88999a8286` accounts for
17 files. Fourteen have replacement runs. The three [accepted losses](README.md#accepted-losses)
still lack equivalent automation.

## How to verify the evidence

Open each [recorded run](moved.tsv) in Builds in the named repository.
Match the full head SHA, project, pipeline, ref and trigger. Confirm the
attempt was assigned a machine, completed and exited zero. Both the run
and attempt must have passed. A queued, superseded or no-work run provides
no execution evidence. Keep only these fields, without logs or inputs.

I verified 15 distinct runs across 14 rows. Some rows reuse a pipeline.
For example, Sough runs its devnet task inside `sough/test`. The two
advisory runs originated from the schedule. For scheduled runs the raw
trigger kind is manual, so use the [same origin check as Builds](https://code.rawkode.dev/tartan/monorepo/-/blob/main/extensions/cuenv-build/src/run.rs).
The recorded branch pushes do not demonstrate external pull isolation.
The audit checks consistency with this snapshot. It cannot authenticate
the snapshot or determine whether a release reached a device.

## Google Play

Tartan's production environment listed both manual main releases as
passed. Dern ran `run_01maqw2wtk3zgqe6dshp4v09hd` at
`4234764068a32ac4e46e4cc29ca2ab19803d08a3`. Sough ran
`run_01maqhmgp8cxw3ndrvng3vv6kp` at
`c76f8fa84387286f319c72d771362ee3fc90a24b`. Neither store was queried.

In [Dern](https://code.rawkode.dev/applications/dern) at that revision,
`scripts/publish-play.sh` defaults to the next code from Play and the
current commit as its release name. The former Flutter offset and the
commit count no longer allocate new codes. The next-code lookup creates
an edit, reads the bundles and attempts to delete the edit. It refuses
an unknown high-water mark. Validation also uploads a bundle into an
edit before discarding it. Neither operation is read-only.

The lookup and the later upload are separate. A passing run does not
establish exclusive write access. Before relying on serialized allocation,
verify one authorized writer for all Play edits, including validation.
Reserve an explicit `DERN_BUILD_NUMBER` above both Play's verified maximum
and all prior reservations. Bind `DERN_RELEASE_NAME` to the reviewed full
main SHA. Check the final bundle's code and signing identity. Keep the
uploader's checks of the Play maximum and returned code. Hold the lock
through commit or discard and reconcile uncertain outcomes before retry.
Never reuse a reservation.

## Uncovered tests

- The last observed `android-devices` run, `run_01maqk7vr6xxzj4j740f9kr6v1`,
  failed on `a69af3bd06f18562979f01ded480752215351287` with exit 3.
  Prove the managed-device security checks and 16 KB boot on a fresh
  runner with enough disk before restoring the daily schedule.
- The 12 Dern pipelines include a Linux binding check. None runs an iOS
  simulator. #234 closed without providing that proof. The [Namespace
  macOS application backend](https://namespace.so/docs/architecture/compute/macos#running-custom-applications)
  needs a Darwin ARM64 launcher. First confirm entitlement, region, capacity,
  cost approval, VM lifetime and a stable Xcode image with an iPhone runtime.
  The historical estimate and prerequisites are available with
  `git show 9532e7b9c6c6f569579536af60331116ffcba245:tools/workflow-inventory/dern.md`.
  The move superseded that document's workflow status.
- In an approved isolated smoke run, verify the exact checkout and call
  `scripts/ios.sh --test` from the new Dern root through cuenv. Use no
  signing, secrets or deployment identity. Check the native
  `ios/DernMobileFFI.xcframework`, fail on changed or untracked
  `ios/Generated` output and require real DernKitTests on an iPhone
  simulator. Record Xcode, runtime, test counts and a sanitized xcresult
  with the exact Tartan attempt. Verify reporting and cleanup on failure.
- The CLI still lacks the reproducible double build, checksums, SBOM,
  provenance and draft release described in the accepted loss.
