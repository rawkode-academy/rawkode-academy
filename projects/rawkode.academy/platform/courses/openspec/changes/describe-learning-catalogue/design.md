## Context

Source snapshot for `projects/rawkode.academy/platform/courses` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### Course membership and the route key

Courses, modules and paths have individual D1 IDs and entity resolvers. A module belongs to a course and is located within it by file-name slug. Authors, technologies and optional videos resolve by external references. The module list and parent lookups batch by request in chunks of up to 90 keys.

### The reader supplies content and configuration

The `COURSES` read binding exposes document bodies, resources, embed settings and optional signup configuration. It does not execute embeds, enrol anyone or enforce draft visibility. Path records carry prerequisites and estimated duration in minutes. Their video sequence is content in the body. Consumers decide which modules to show and how to render embedded content.

## Operational limits and recovery

Missing resources become an empty list. A cover requires a URL and nonzero width and height. When a route fails, check the course ID and stored slug, then use the Worker trace to distinguish a missing module from a failed related-entity load. The local suite checks both batching and the rich-text representation of asides.

## Evidence

- [`read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/courses/read-model/schema.ts)
- [`read-model/batch.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/courses/read-model/batch.ts)
- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/courses/data-model/schema.ts)
- [`tests/read-model.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/courses/tests/read-model.test.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/courses/service.cue)
- [`/projects/rawkode.academy/api/wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/api/wrangler.jsonc)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/codegen/platform-service.cue)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/courses/env.cue)
