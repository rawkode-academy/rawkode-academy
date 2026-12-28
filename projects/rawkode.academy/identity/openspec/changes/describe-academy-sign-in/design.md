## Context

Source snapshot for `projects/rawkode.academy/identity` at `2d97f2d918f6571a98135881bd00183a2bc3b4f7`. The evidence below describes the checkout, without a production check.

## Decisions

### Separate interactive sign-in and client access

Astro serves Better Auth under `/auth`. Discovery rewrites to the provider's well-known route. GitHub supplies social sign-in. Drizzle and D1 hold accounts, sessions, OAuth applications, grants, access tokens and organisation membership. The session settings specify an Academy domain cookie, a five-minute cookie cache, seven-day expiry and daily update age. The mobile endpoint instead checks a bearer against stored access tokens. `AccountStats.countAccounts` returns an aggregate through a Worker binding.

### Select user information per client

The profile scope supplies numeric epoch seconds for a valid updated time. Klustered requires a refreshed GitHub login. The website needs one when none is stored. Tools MCP, the portal and the website with a previous value can fall back after a refresh error. Tartan gets no login on a failed refresh. Only the portal receives the additional organisation ID and role list from this hook.

### Treat the administrator, client role and membership as different authorities

The admin APIs check the current session and configured administrator list. The UI manages organisations, members, teams and assignments. An application role is selected from the client registry. The Warpgate client registers three roles: admin and operator open the private apps except OpenClaw, and `openclaw` opens OpenClaw (which also keeps its own list of people). Organisation membership is a separate record, with owner, admin, moderator, contributor and member roles. The organization plugin sets limits of five organisations, ten teams and 100 memberships with 48-hour invitations.

### Bind grants to stable identities

The access assignment stores user, client, role, grantor, reason and optional expiry. Writes remove OAuth token rows scoped to that user and client. A GitHub lookup produces an account ID for direct or pending membership. A session hook attempts to claim pending entries. The gateway's internal membership lookup accepts a constrained user ID on the internal hostname, returning ordered organisation IDs and roles. It relies on the service-routing boundary.

## Operational limits and recovery

The authorization wrapper can redirect a signed-in website, Klustered or Waddle user missing a username through GitHub again. Continuation requires a same-origin authorize URL for a listed client and returns 503 if the login is still missing. Inspect sign-in and username-refresh events separately from session validity. Mobile lookup maps persistence failures to 503 and marks responses private and no-store. Provider settings, database migrations and configured secrets must agree. The Warpgate web client is disabled without its own secret.

Assignment updates and token deletion are separate statements. Existing consumer sessions can outlive a change. A failed pending-membership claim is logged without stopping sign-in. Check the assignment or pending record and obtain fresh user information before diagnosing the consuming application. The registry describes available roles. Enforcement of client permissions belongs to the consuming service.

## Evidence

- [`src/worker.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/worker.ts)
- [`src/lib/auth.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/lib/auth.ts)
- [`src/lib/native-pkce.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/lib/native-pkce.ts)
- [`src/lib/standard-claims.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/lib/standard-claims.ts)
- [`src/lib/analytics.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/lib/analytics.ts)
- [`src/db/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/db/schema.ts)
- [`src/pages/.well-known/openid-configuration.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/pages/.well-known/openid-configuration.ts)
- [`src/pages/auth/[...all].ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/pages/auth/%5B...all%5D.ts)
- [`src/pages/api/mobile/session.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/pages/api/mobile/session.ts)
- [`src/lib/native-pkce.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/lib/native-pkce.test.ts)
- [`src/lib/standard-claims.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/lib/standard-claims.test.ts)
- [`src/lib/cloud-clients.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/lib/cloud-clients.test.ts)
- [`src/lib/tartan-username.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/lib/tartan-username.test.ts)
- [`wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/wrangler.jsonc)
- [`src/lib/admin-auth.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/lib/admin-auth.ts)
- [`src/lib/access-applications.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/lib/access-applications.ts)
- [`src/lib/access-applications.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/lib/access-applications.test.ts)
- [`src/lib/access-claims.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/lib/access-claims.ts)
- [`src/lib/access-claims.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/lib/access-claims.test.ts)
- [`src/lib/org-github-members.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/lib/org-github-members.ts)
- [`src/lib/github-profile.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/lib/github-profile.test.ts)
- [`src/pages/api/admin/access-assignments.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/pages/api/admin/access-assignments.ts)
- [`src/pages/api/admin/access-assignments/[id].ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/pages/api/admin/access-assignments/%5Bid%5D.ts)
- [`src/pages/api/admin/org-github-members.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/pages/api/admin/org-github-members.ts)
- [`src/pages/api/internal/memberships.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/pages/api/internal/memberships.ts)
- [`src/components/admin/App.tsx`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/components/admin/App.tsx)
- [`migrations/0013_add_access_assignments.sql`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/migrations/0013_add_access_assignments.sql)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/env.cue)
