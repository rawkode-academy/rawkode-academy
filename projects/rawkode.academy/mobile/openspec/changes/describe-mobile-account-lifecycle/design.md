## Context

Source snapshot for `projects/rawkode.academy/mobile` at `adb70e3fe8d0993ad0c657515db5ab07f41b2a32`. The evidence below describes the checkout, without a production check.

## Decisions

### Use the public mobile client

AppAuth requests openid, profile, email and offline access with the academy.rawkode.app scheme and /oauth2redirect path. The client loads the user from Identity's GET /api/mobile/session and stores access and refresh credentials together in secure storage. Restore supports older separate keys. New saves remove those keys after the pair is written. Game calls use a bearer header on the Academy host. A generation counter prevents stale requests from signing the user back in across sign-out.

### Generate native projects for their target

The Android workflow pins Flutter 3.27.4 and Java 17. The setup script requires a matching fresh Gradle template, sets minimum SDK 23 and installs the redirect scheme, network permission and application task affinity. The merged debug manifest check requires a private AppAuth management activity sharing the task and an exported browsable redirect receiver. The Apple script updates URL schemes and macOS client entitlements. The repository does not contain final generated runners.

### Validate before replacing the saved response

The client posts the course or video GraphQL query to the public API with a 20-second timeout. It caches separate raw response bodies in shared preferences and reapplies publication filters when reading them. The view shows a cached indicator during recovery. Course content is reduced to text. Video playback uses the content domain's HLS playlist by video ID. A video dated in the future opens a view with no player that says the session has not started; once its date has passed the app requests the HLS playlist and shows an error message if the stream cannot be loaded.

### Limit image storage and reject incomplete ranges

The thumbnail cache has a 30-day stale period and 400-object limit. Its file service checks for a contiguous full range from zero on 206, validates the streamed size and enforces a five MiB limit. It presents a complete image as 200 to the cache.

### Separate local progress from submitted results

The home screen gates both games and the profile on the account. Shared preferences keys include user and day or week. Kubele uses a UTC rotation from 13 October 2026, normalises to uppercase A–Z, handles repeated letters and reads server stats before resuming local guesses. A finished local game with no server result is submitted. The share string contains coloured marks and a result.

### Bind CNIcon to the current weekly challenge

The client fetches status, then five rounds for the current Monday week when needed. It validates the pool and saved option, timing and deadline data. HTTPS logo fetches require complete responses up to one MiB. Correct answers earn 500 plus up to 500 for speed, multiplied by a streak factor rising by 0.1 per additional correct answer to 1.5, with rounding. The client sends week, score and supporting stats to the website and can read the leaderboard.

## Operational limits and recovery

Requests time out after 15 seconds and token refresh after 20. Transient refresh errors surface a retry message. Sign-out waits for a pending refresh, attempts remote deletion with a ten-second timeout and then clears the user and stored credentials. A failed local delete sets a retry flag. Failure to revoke remotely means the remote grant may persist. Avoid including server text or credentials in user diagnostics. The README still calls out Windows and Linux sign-in support as a gap.

A storage failure after a successful refresh leaves fresh data visible. A corrupt saved response is treated as a miss. With no usable data the view offers retry. Offline browsing only covers locally available data. The image cache is separate from the stream and does not download lessons for offline playback.

A local save error can interrupt the timer. Bad weekly data produces a reopen-to-retry message. Stored progress is local to the device and scoped by account. The website decides whether an attempt counts and can return an existing score. The local tests exercise widgets and synthetic responses. They establish no production account, deployment or app-store status.

## Evidence

- [`pubspec.yaml`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/pubspec.yaml)
- [`README.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/README.md)
- [`lib/main.dart`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/lib/main.dart)
- [`lib/account.dart`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/lib/account.dart)
- [`tool/configure_android.py`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/tool/configure_android.py)
- [`tool/configure_apple.py`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/tool/configure_apple.py)
- [`tool/verify_android_callback.py`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/tool/verify_android_callback.py)
- [`test/account_test.dart`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/test/account_test.dart)
- [`/.github/workflows/rawkode-academy-mobile.yml`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/.github/workflows/rawkode-academy-mobile.yml)
- [`/projects/rawkode.academy/identity/src/pages/api/mobile/session.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/identity/src/pages/api/mobile/session.ts)
- [`/projects/rawkode.academy/website/src/middleware/auth.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/middleware/auth.ts)
- [`/projects/rawkode.academy/website/src/lib/auth/mobile.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/auth/mobile.ts)
- [`lib/catalog_service.dart`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/lib/catalog_service.dart)
- [`lib/catalog_screen.dart`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/lib/catalog_screen.dart)
- [`lib/thumbnail_cache.dart`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/lib/thumbnail_cache.dart)
- [`test/catalog_service_test.dart`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/test/catalog_service_test.dart)
- [`test/catalog_screen_test.dart`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/test/catalog_screen_test.dart)
- [`test/thumbnail_cache_test.dart`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/test/thumbnail_cache_test.dart)
- [`test/design_preview_test.dart`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/test/design_preview_test.dart)
- [`lib/kubele.dart`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/lib/kubele.dart)
- [`lib/kubele_screen.dart`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/lib/kubele_screen.dart)
- [`lib/cnicon.dart`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/lib/cnicon.dart)
- [`lib/cnicon_screen.dart`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/lib/cnicon_screen.dart)
- [`lib/profile_screen.dart`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/lib/profile_screen.dart)
- [`test/kubele_test.dart`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/test/kubele_test.dart)
- [`test/kubele_screen_test.dart`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/test/kubele_screen_test.dart)
- [`test/cnicon_test.dart`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/test/cnicon_test.dart)
- [`test/cnicon_screen_test.dart`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/mobile/test/cnicon_screen_test.dart)
- [`/projects/rawkode.academy/website/src/pages/api/games/kubele/stats.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/api/games/kubele/stats.ts)
- [`/projects/rawkode.academy/website/src/pages/api/games/cnicon/score.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/api/games/cnicon/score.ts)
