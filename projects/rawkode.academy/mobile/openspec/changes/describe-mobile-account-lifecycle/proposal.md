## Why

The app has its own manifest, tests and generated platform setup outside the Cuenv project map. It combines a public catalogue with account-dependent games. The account boundary spans a browser callback, secure device storage and a mobile-only session endpoint.

## What Changes

Record the current behaviour of `projects/rawkode.academy/mobile` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`mobile-account-lifecycle`](specs/mobile-account-lifecycle/spec.md) — Authenticate the Flutter client against Academy Identity and recover from credential rotation, connectivity failures and sign-out.
- [`mobile-learning-catalogue`](specs/mobile-learning-catalogue/spec.md) — Show public courses, lessons and scheduled or recorded video, retaining the last usable catalogue during outages.
- [`mobile-game-progress`](specs/mobile-game-progress/spec.md) — Resume daily Kubele guesses and weekly CNIcon rounds under the signed-in player's account.

## Impact

Documentation only. No runtime or deployment changes.
