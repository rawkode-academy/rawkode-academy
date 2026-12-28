## Context

Source snapshot for `projects/rawkode.academy/platform/brackets` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### The application is scoped to a bracket

The write Worker receives validated command objects via `BRACKETS_WRITE`. It associates a user with a competitor in one season, then creates or renews an application for a bracket. Teams have memberships, captains and revocable invites. Separate registration and application decisions exist. The client must authenticate the supplied user and authorise admin actions. Membership and captain checks happen in the service for team operations.

### The schedule is a projection of matches

The D1 model relates shows, seasons, brackets, breaks, applications, seeded entries, matches and results. The federated schema exposes schedules, open brackets, the first live match and participation using the gateway user context. A rejected application does not count as applied. Generation and result recording return workflow IDs. The result workflow updates or inserts a result before advancing the draw.

## Operational limits and recovery

Inspect the workflow ID and the schedule together after an error. A completed match can precede creation of the next round. Generating again when matches exist is rejected. The generator allows an unpaired last entry and does not automatically complete its match. The username and season-transfer tests exercise planning rules separately from those workflows.

## Evidence

- [`read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/brackets/read-model/schema.ts)
- [`write-model/main.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/brackets/write-model/main.ts)
- [`write-model/generateBracket.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/brackets/write-model/generateBracket.ts)
- [`write-model/recordResult.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/brackets/write-model/recordResult.ts)
- [`write-model/schedule.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/brackets/write-model/schedule.ts)
- [`write-model/competitor-username.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/brackets/write-model/competitor-username.test.ts)
- [`write-model/season-transfer.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/brackets/write-model/season-transfer.test.ts)
- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/brackets/data-model/schema.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/brackets/service.cue)
- [`/projects/klustered.dev/src/lib/brackets-write.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/klustered.dev/src/lib/brackets-write.ts)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/brackets/env.cue)
