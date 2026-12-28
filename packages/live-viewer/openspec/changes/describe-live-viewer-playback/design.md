## Context

Source snapshot for `packages/live-viewer` at `adb70e3fe8d0993ad0c657515db5ab07f41b2a32`. The evidence below describes the checkout, without a production check.

## Decisions

### Separate state polling from WebRTC

The caller supplies a loader and calls refresh. A generation counter and abort signal protect successive calls. The default eight-second limit checks both wall and monotonic time. The playback factory takes a video element and a status callback. It creates receive-only video and audio transceivers, waits up to five seconds for ICE, posts application/sdp and applies the returned answer.

### Tie media and resource lifetime to an attempt

An incoming track is attached to the attempt's MediaStream. Loaded data or playback must have ready state at least two, positive dimensions and the current stream. After negotiation the media watchdog gets a fresh interval if needed. The caller supplies a trusted URL. A server Location is resolved relative to it and used for best-effort DELETE. The package manages no user authentication, remote policy or persistent state.

## Operational limits and recovery

Negotiation and media each default to 15 seconds. Failures and disconnects can retry after five seconds. Closing aborts in-flight operations, removes listeners and detaches only the matching stream. Cleanup has a separate five-second timeout and ignores errors. Missing Location leaves no deletion target. Observe connecting, live and failed via the status callback. Browser autoplay can still require interaction.

## Evidence

- [`package.json`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/live-viewer/package.json)
- [`src/index.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/live-viewer/src/index.ts)
- [`/projects/rawkode.academy/website/src/tests/live-viewer.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/tests/live-viewer.test.ts)
- [`/projects/rawkode.academy/website/src/tests/whep-player.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/tests/whep-player.test.ts)
- [`/projects/rawkode.academy/website/src/tests/live-stream-gate.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/tests/live-stream-gate.test.ts)
- [`/projects/rawkode.arcade/src/tests/live-viewer.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.arcade/src/tests/live-viewer.test.ts)
