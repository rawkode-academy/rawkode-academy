## Context

Source snapshot for `projects/rawkode.academy/codegen` at `2d97f2d918f6571a98135881bd00183a2bc3b4f7`. The evidence below describes the checkout, without a production check.

## Decisions

### Compose feature flags into concrete files

`#PlatformService` requires a lowercase service name beginning with a letter. Data and read models default on, write and HTTP off. The service prefix defaults to platform. Managed outputs include package, TypeScript, Biome and Worker config, README, optional Drizzle and migration config and the read entrypoint and schema publisher. Write and HTTP entrypoints are scaffolds. Service-specific schemas, handlers and migrations remain inputs.

### Share bindings without sharing workflow ownership

Modes select read-model, write-model or HTTP and reject unknown names. HTTP uses the rpc suffix. Every service receives the analytics binding plus configured resources. Workflow exports and handles belong to the write mode alone. Generated Yoga always reads the gateway user ID. The opt-in auth flag adds username, roles and parsed organisations for the two collaboration services. Builders assume gateway-originated identity metadata. A mode name alone imposes no read-only restriction on GraphQL resolvers.

### Generate build and delivery tasks

The service-level pull request path includes optional tests and deployment dry runs. Its test command skips a missing tests directory. The default production command list orders qualifying D1 migrations, then enabled Worker deployments without provisioning. Inputs include service settings and the shared generator. The separate `academy-service-checks` project imports these declarations. It runs the generated tests in a subshell, checks local D1 migrations where required and then bundles. Content and game share cards select `none`. For those two, any generated migration config or migration directory fails the check. The production command list and the local rehearsal have separate purposes. ADR 0002 records an earlier Restate direction. The generator emits Cloudflare Workers and Workflows.

## Operational limits and recovery

Run `cuenv sync -A` at repository root before installing or validating generated consumers. Inspect the sync diff for unrelated lock churn. The individual mode commands are joined into a shell script. Ordering does not imply atomic deployment. Generated observability config enables invocation logs and traces. A local schema build can validate generated publishers without validating production bindings or running a migration.

## Evidence

- [`platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/codegen/platform-service.cue)
- [`/projects/rawkode.academy/content/service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/content/service.cue)
- [`/projects/rawkode.academy/platform/email-preferences/service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/email-preferences/service.cue)
- [`/projects/rawkode.academy/platform/collaboration-reviews/service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/collaboration-reviews/service.cue)
- [`/projects/rawkode.academy/platform/video-collaborations/service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/video-collaborations/service.cue)
- [`/projects/rawkode.academy/platform/watch-history/service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/watch-history/service.cue)
- [`/tools/academy-service-checks/env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/tools/academy-service-checks/env.cue)
- [`/tools/academy-service-checks/migrations.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/tools/academy-service-checks/migrations.ts)
- [`/tools/academy-service-checks/migrations.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/tools/academy-service-checks/migrations.test.ts)
- [`/projects/rawkode.academy/documentation/decisions/0002-service-composition.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/documentation/decisions/0002-service-composition.md)
- [`/AGENTS.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/AGENTS.md)
