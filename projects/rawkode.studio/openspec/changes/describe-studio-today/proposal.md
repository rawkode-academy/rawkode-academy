## Why

Studio has no specifications. What it promises is spread over its code, tests, README and runbooks, so a change to it has nothing to be checked against.

This describes Studio as it works today, read from the code on main. It changes no behaviour. Every later feature then starts as a small difference to these documents.

## What Changes

- **Ten capabilities are written down**, gaps included. Where Studio lacks something, the specification says so instead of describing what we would like.
- **Two stale documents are corrected**: the README says that CI does not deploy, but main does; the platform notes say that invites do not expire, but they do.
- **No code changes.**

## Capabilities

### New Capabilities
- `studio-access`: who can sign in, and who can manage a session.
- `studio-sessions`: creating, listing and ending test and production sessions.
- `contributor-room`: guest invites and joining the room.
- `source-admission`: what keeps cameras, screens and audio backstage until a producer admits them.
- `programme-control`: scenes, Preview, Programme, Take, and keeping several producers in step.
- `live-publishing`: going live, staying live, stopping, and taking over a broken publisher.
- `public-live-state`: what the Academy website and viewers are told.
- `programme-recording`: recording the programme and handing it to the video library.
- `contributor-local-recording`: a contributor's own recording, kept in their browser.
- `broadcast-outputs`: the separate RTMPS and SRT input and its destinations.

## Not part of this

- New features. Each gets its own change after this one.
- Moving Studio's CI from GitHub Actions to Tartan, which belongs to the wider move.
- Judging whether today's behaviour is right. Approving this records it and does not promise to keep it.

## Impact

- New: `projects/rawkode.studio/openspec`, and `tartan.cue`, which gives Studio its specifications tab.
- Changed later, by the tasks: `README.md` and `docs/platform-capabilities.md`.
- Merging this does not deploy Studio.
