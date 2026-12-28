## Context

Source snapshot for `projects/rawkode.academy/api` at `2d97f2d918f6571a98135881bd00183a2bc3b4f7`. The evidence below describes the checkout, without a production check.

## Decisions

### Use the collected files as composition input

The API build starts with an empty schemas directory. It runs the local read-model publisher in each of 29 listed platform services and copies the resulting SDL. The composer parses every GraphQL file present and writes `supergraph.graphql`. Its older `SUBGRAPHS` constant is unused. Supporters and show seasons are collected and mapped to bindings but are absent from that constant. The four island game names in that constant have no route through this binding map. The Worker imports the output as text.

### Forward request context through explicit bindings

Hive serves GraphQL and the interactive browser interface at `/` with health at `/health`. Credentialed CORS lists the Academy apex and www domains plus localhost ports 4321 and 3000. The HTTP transport resolves a mapped binding, prints the GraphQL document and sends query and variables in a JSON POST to the internal root. It constructs new gateway headers from verified user information, without forwarding the original cookies or bearer. The receiving service decides field permissions.

### Resolve identity before executing a subgraph

An Authorization value takes precedence over cookies. Bearer validation asks Identity for userinfo, requires a string subject and filters the namespaced role and organisation arrays. The cookie path forwards only Better Auth cookies to the session endpoint and separately asks for memberships. User ID and email plus available name, login, roles and organisations form the downstream projection. This transport supplies no JWT object to resolvers.

## Operational limits and recovery

An unavailable identity service can leave a request anonymous. Membership lookup failure keeps the signed-in user but hides organisations. An unknown subgraph, missing binding or non-success subgraph HTTP response raises a transport error. The last case includes the upstream text in diagnostics. Treat it as potentially sensitive. A GraphQL error can travel in HTTP 200. An exception escaping the runtime is logged and returned as JSON 500. The module caches the runtime and schedules disposal through the execution context.

## Evidence

- [`scripts/collect-schemas.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/api/scripts/collect-schemas.ts)
- [`scripts/compose.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/api/scripts/compose.ts)
- [`src/index.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/api/src/index.ts)
- [`src/auth/index.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/api/src/auth/index.ts)
- [`src/transport/service-binding.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/api/src/transport/service-binding.ts)
- [`wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/api/wrangler.jsonc)
- [`package.json`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/api/package.json)
- [`/projects/rawkode.academy/identity/src/pages/api/internal/memberships.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/identity/src/pages/api/internal/memberships.ts)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/codegen/platform-service.cue)
- [`/projects/rawkode.academy/documentation/decisions/0002-service-composition.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/documentation/decisions/0002-service-composition.md)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/api/env.cue)
