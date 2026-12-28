## Context

Source snapshot for `projects/rawkode.academy/platform/collaboration-reviews` at `2d97f2d918f6571a98135881bd00183a2bc3b4f7`. The evidence below describes the checkout, without a production check.

## Decisions

### Scope reads and decisions separately

GraphQL uses the gateway's user, roles and memberships. Staff with `collab_admin` can see all reviews. A signed-in organisation member can see that organisation's reviews through `review`, `reviews` and `Collaborator.reviews`. Staff deliver, triage and resolve. A partner can withdraw their own new unresolved feedback. A partner owner or admin can approve for the partner, while staff act only for staff even with overlapping memberships.

### Use a versioned approval record

D1 stores reviews, versions, comments, approvals and the publication outbox. Legacy `openReview` validates an HTTPS URL. Stored `deliverReviewCut` requires a canonical MP4 key and consecutive version. Staff set YouTube information until a publication row exists. Staff approval of a stored cut requires only the YouTube title. Title and description are bounded at 100 characters and 5000 bytes and exclude angle brackets. A D1 batch records the side's approval, conditionally closes the current cut when both sides agree and queues a publication for a stored cut only.

## Operational limits and recovery

The resolver checks a draft key but does not fetch R2 to confirm its contents. The publisher checks the object when it copies the cut. Refresh after a version conflict. Only staff can read publication errors, stream URLs and YouTube IDs. A failed publication can be requeued by staff, incrementing the attempt and clearing the previous workflow reference and error. The API exposes per-side approvals and publication status for diagnosis.

## Evidence

- [`read-model/policy.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/collaboration-reviews/read-model/policy.ts)
- [`read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/collaboration-reviews/read-model/schema.ts)
- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/collaboration-reviews/data-model/schema.ts)
- [`data-model/migrations/0000_init.sql`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/collaboration-reviews/data-model/migrations/0000_init.sql)
- [`data-model/migrations/0001_cuts_approvals_publication.sql`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/collaboration-reviews/data-model/migrations/0001_cuts_approvals_publication.sql)
- [`tests/cuts.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/collaboration-reviews/tests/cuts.test.ts)
- [`tests/read-model.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/collaboration-reviews/tests/read-model.test.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/collaboration-reviews/service.cue)
- [`/projects/rawkode.academy/platform/collaboration-publisher/src/publish.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/collaboration-publisher/src/publish.ts)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/collaboration-reviews/env.cue)
