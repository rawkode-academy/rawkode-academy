## Context

Source snapshot for `projects/klustered.dev` at `adb70e3fe8d0993ad0c657515db5ab07f41b2a32`. The evidence below describes the checkout, without a production check.

## Decisions

### Resolve the person before creating a session

The sign-in route and callback use the portal's OIDC client, state and a PKCE verifier. A successful callback requires userinfo with a subject and GitHub username. It synchronises that username through BRACKETS_WRITE before storing the user and expiry under a random session ID in KV. The HTTP-only SameSite Lax session cookie uses Secure on HTTPS and lasts seven days. The middleware uses the server helper in lib/auth/server.ts. Configured subject IDs determine administrator membership. An administrator also receives the competitor role.

### Distinguish pages from commands

Unauthenticated visits under /admin, /me and /join redirect to sign-in. The /api endpoints check their own user or admin role before a mutation. All 22 admin handlers include the role check. Competitors can form, rename or leave teams and issue or revoke invites through the team form. An invitation POST supplies the token plus the current user's identity to the service. That service determines membership eligibility. The robots response disallows crawling, independent of access control.

### Read current sides and delegate decisions

Drizzle reads the shared brackets D1 binding. The typed RPC binding sends season, registration, team, entry, break, competitor and match commands to the platform writer. Generating a bracket or recording a result can initiate workflow work. A form redirect acknowledges command submission. Live-end resolves the selected winner against the match and sends its entry ID, notes and recorder. The regular result route can also send scores and resolution time. Summer-to-Winter transfer parses UTC dates and reports service counts in the redirect.

## Operational limits and recovery

A synchronisation error whose message contains "already assigned" returns 409 and needs administrative reconciliation. Other synchronisation failures log the error and return 502 without a new session. The people helper tries the gateway binding with an eight-second timeout and can use a last good memo after its five-minute freshness window. A cold failed lookup throws. Worker logs and traces are configured. Check the platform state before resubmitting a workflow-backed operation. Testing used neither a live login nor a real tournament.

## Evidence

- [`README.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/klustered.dev/README.md)
- [`wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/klustered.dev/wrangler.jsonc)
- [`src/middleware.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/klustered.dev/src/middleware.ts)
- [`src/lib/auth/server.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/klustered.dev/src/lib/auth/server.ts)
- [`src/pages/api/auth/callback.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/klustered.dev/src/pages/api/auth/callback.ts)
- [`src/lib/people.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/klustered.dev/src/lib/people.ts)
- [`src/db/client.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/klustered.dev/src/db/client.ts)
- [`src/db/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/klustered.dev/src/db/schema.ts)
- [`src/lib/brackets-write.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/klustered.dev/src/lib/brackets-write.ts)
- [`src/lib/match-admin.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/klustered.dev/src/lib/match-admin.ts)
- [`src/lib/match-admin.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/klustered.dev/src/lib/match-admin.test.ts)
- [`src/pages/api/me/team.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/klustered.dev/src/pages/api/me/team.ts)
- [`src/pages/api/join/[token].ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/klustered.dev/src/pages/api/join/%5Btoken%5D.ts)
- [`src/pages/api/admin/brackets/[id]/generate.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/klustered.dev/src/pages/api/admin/brackets/%5Bid%5D/generate.ts)
- [`src/pages/api/admin/matches/[id]/edit.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/klustered.dev/src/pages/api/admin/matches/%5Bid%5D/edit.ts)
- [`src/pages/api/admin/matches/[id]/result.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/klustered.dev/src/pages/api/admin/matches/%5Bid%5D/result.ts)
- [`src/pages/api/admin/matches/[id]/live/end.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/klustered.dev/src/pages/api/admin/matches/%5Bid%5D/live/end.ts)
- [`src/pages/api/admin/seasons/transfer-summer-to-winter.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/klustered.dev/src/pages/api/admin/seasons/transfer-summer-to-winter.ts)
- [`src/pages/robots.txt.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/klustered.dev/src/pages/robots.txt.ts)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/klustered.dev/env.cue)
