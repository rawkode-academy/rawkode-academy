# Worker bundle checks

Run from a clean checkout with the repository's pinned tools.

```sh
cuenv sync -A
bun test tools/academy-service-checks/bundles.test.ts
cuenv ci --pipeline bundles --path tools/academy-service-checks --context-file "$context"
```

The bundles pipeline shares the existing pinned runtime with the Academy
service checks. It has its own workspace task and no release environment.
Use a Tartan context for the exact checkout and a comparable base. The
manual event selects all three tasks. A source change selects its own Worker.
Shared inputs such as the Bun lock, workspace helper or this directory select
all three. Each task runs without a deployment environment. The workspace
helper uses the existing frozen install with lifecycle scripts disabled.
Use a credential-free runner. The tasks keep access to the CUE module
and Bun package caches while isolating user configuration and CLI state.

| Worker | What the check runs |
| --- | --- |
| Rawkode Link | Redirect tests and a CF dry run with provisioning disabled |
| Observability Collector | The collector's Bun tests and a Wrangler dry run |
| Transcriptions | Nova-3 and WebVTT tests, then a Wrangler dry run with the owner's config |

Use the task results and exit codes on the exact head. A no-work result
only verifies exclusion. No upload, rollout, transcription scheduling,
maintenance, state change or production credential is part of this check.

Keep all three existing main and manual deployments and the separate Basin
maintenance workflow. Before retiring any, prove the trusted writer, deployed
version, smoke checks and rollback separately. To withdraw these checks,
revert this change and recheck the applied pipeline list.
