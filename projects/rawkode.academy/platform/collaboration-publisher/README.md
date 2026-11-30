# collaboration-publisher

Publishes a partner review's approved cut, once. When both sides approve the
same cut on the partner portal, `collaboration-reviews` approves the review and
queues a row in `review_publications` (an outbox, in the same transaction).
Every minute this Worker's cron starts a Cloudflare Workflow
(`collaboration-review-publish`, instance `publish-<review>-<attempt>`) for each
queued row. The workflow:

1. **Loads the cut** and checks again that both sides approved this cut and the
   review is approved. Nothing else is ever published.
2. **Copies it out of the private drafts bucket** (`rawkode-academy-review-drafts`)
   into `rawkode-academy-content` at
   `studio/recordings/collaboration-reviews/<reviewId>-v<cut>/source.mp4`.
   Released media never depends on the drafts bucket after this. The content
   bucket is public, so this copy (like the HLS in `videos/<videoId>/`) is
   reachable by anyone who knows the video id; what keeps an unreleased cut
   private is that its video id isn't published until release.
3. **Hands it to `studio-recording-ingest`** by writing `ready.json` beside it,
   following `studio-recording-ingest/src/contracts.ts`: `videoId` is the
   review's video, `sourceEtag` the copy's ETag, `outputPrefix`
   `videos/<videoId>/`. A video id is encoded once: if `videos/<videoId>/`
   already belongs to another recording (or has a stream without a status), the
   publication fails instead of re-encoding.
4. **Uploads it to YouTube** through `youtube-sync`'s `Uploads` entrypoint, the
   only YouTube writer: Unlisted, not made for kids, with the review's YouTube
   title, description and playlist. A used-up quota sleeps until the reset.
5. **Waits for the encode**: polls `videos/<videoId>/transcode-status.json` every
   two minutes until `complete`, up to `HLS_WAIT_HOURS`. The transcoding job
   remuxes the cut to `original.mkv`, extracts `original.mp3` and writes the HLS
   into `videos/<videoId>/` with `rclone copy` (it never deletes), the same
   layout as every video the importer brought in. The publication isn't marked
   published until `original.mkv`, `original.mp3` and `stream.m3u8` are there.
   The video id must be a cuid2, like every Academy video id.
6. **Marks it published** (the publication and the review) with the YouTube id
   and stream URL, and **emails David** (`NOTIFY_EMAIL`) through
   `platform-email-service-rpc`. Nobody else is told: telling the partner is
   David's call. Nothing is released on rawkode.academy: no `platform-videos`,
   `video_collaborations` or `video-channels` rows are written.

Each step is idempotent and retried. A step that can't succeed (an unapproved
cut, a missing draft, a video id that's already encoded, YouTube refusing the
upload) fails the publication; staff see the reason on the review page and can
retry it, which queues attempt N+1 and resumes where the last one stopped (the
copy, the marker and the YouTube upload are all reused).

## Bindings

| Binding | What |
| --- | --- |
| `DB` | `platform-collaboration-reviews` D1 (migrations live in `collaboration-reviews`) |
| `DRAFTS` | R2 `rawkode-academy-review-drafts` (read the approved cut) |
| `CONTENT` | R2 `rawkode-academy-content` (the copy, `ready.json`, the encode's status) |
| `YOUTUBE` | `rawkode-academy-youtube-sync`, entrypoint `Uploads` |
| `EMAIL` | `platform-email-service-rpc` |
| `PUBLISH` | Workflow `collaboration-review-publish` |

No secrets and no public URL (`workers_dev` is off).

## Before it can publish

- `youtube-sync` deployed with its `Uploads` entrypoint and `MEDIA` binding.
- The drafts bucket exists (`infrastructure/review-drafts`).
- `studio-recording-ingest` is deployed and verified (`bun run verify:live` in
  its directory, then a rehearsal with a throwaway video id). Until then
  publications wait at "Queued for encoding" and fail after `HLS_WAIT_HOURS`.

## Verify locally

```sh
bun run check
bun run test
bun x wrangler deploy --dry-run --outdir dist
```
