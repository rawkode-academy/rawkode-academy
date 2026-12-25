# Native execution evidence

Look up these IDs in Tartan Builds for `rawkode-academy/monorepo`. Confirm
the head, event, attempt, selected tasks and exit codes. The first runs were on main on
25 December 2026. The repeat runs used a branch head. Each had an assigned
runner instance.
These are check results only. Existing GitHub deployments stay in place.

## Standalone Workers

#245 landed at `95d2397861cf1f380ad69ac9687a496c6cd7539a`. In these three
`check` runs, checkout, cuenv and `standalone` all passed. Each task's test
output showed zero failures. No deployment environment was selected.

| Project | Run | Attempt | Tests passed |
| --- | --- | --- | ---: |
| rawkode-academy-platform-youtube-control | run_01maqa3aw2n598xmfvvv2w4ccy | att_01maqa3aw2223fxj3k475r6t6x | 27 |
| rawkode-academy-platform-youtube-sync | run_01maqa3awcj4jc9kxggmef2566 | att_01maqa3awdqh36evkd5m34ygvr | 87 |
| rawkode-tools-mcp | run_01maqa3ax0g9rqgtv01pafvfs6 | att_01maqa3ax2hr188e7cyq297rmy | 33 |

A later YouTube Sync run on the #248 commit below
(`run_01maqantzxpmbq96b6gxhj6tch`) lost its concurrency lease.
Keep that infrastructure error distinct from the successful #245 run.
When testing an older branch, bring it up to date with main first. The
forge selects pipelines using the applied configuration, then cuenv reads
the branch checkout. A branch that predates #245 can have no `check`
pipeline there.

## Academy service checks

#248 landed at `c234676bf88ad4c652290658f4aaede4cc98cfac`.
`academy-service-checks / check` selected all 35 services in
`run_01maqap28ahgyq8hf4px2cbwey`, attempt `att_01maqap28fvsceazbmdkcsfyjv`.
The runner installed the workspace once. The overall result was passed.
The task stream marked itself finished with zero reported gaps, but
**two services lack complete evidence in this attempt**.

- `people` reported seven passing tests and the start of a dry run. The
  log ends at Wrangler handoff. No completed bundle or task exit is visible.
- `people-biographies` has a successful task exit and bundle. Its six
  expected tests have no visible summary in the native log.

The table counts only observed passing test summaries and completed
`--dry-run` messages. That gives 247 tests and 40 bundle confirmations.
The local rehearsal of #248 had 253 and 41. Never fill a gap in the
native record from a local result. The repeat below covers both services.

| Task | Tests passed | Bundles | Task state |
| --- | ---: | ---: | --- |
| achievements | no suite | 2 | passed |
| adrs | 8 | 1 | passed |
| brackets | no suite | 2 | passed |
| casting-credits | 6 | 1 | passed |
| changelog | 6 | 1 | passed |
| chapters | 2 | 1 | passed |
| collaboration-reviews | 19 | 1 | passed |
| content | no suite | 1 | passed |
| courses | 11 | 1 | passed |
| email-preferences | no suite | 2 | passed |
| emoji-reactions | 85 | 2 | passed |
| episodes | 5 | 1 | passed |
| game-achievements | no suite | 1 | passed |
| game-leaderboard | no suite | 1 | passed |
| game-player-learned-phrases | no suite | 1 | passed |
| game-player-stats | no suite | 1 | passed |
| game-share-cards | no suite | 1 | passed |
| leaderboard | no suite | 2 | passed |
| news | 8 | 1 | passed |
| people | 7 | unverified | still running in the report |
| people-biographies | unverified | 1 | passed |
| people-links | 3 | 1 | passed |
| show-hosts | 3 | 1 | passed |
| show-seasons | no suite | 1 | passed |
| shows | 16 | 1 | passed |
| supporters | no suite | 1 | passed |
| technologies | 16 | 1 | passed |
| testimonials | 4 | 1 | passed |
| transcription-terms | 4 | 1 | passed |
| video-channels | 6 | 1 | passed |
| video-collaborations | 14 | 1 | passed |
| video-guests | 4 | 1 | passed |
| video-technologies | 3 | 1 | passed |
| videos | 17 | 1 | passed |
| watch-history | no suite | 2 | passed |

## Repeat at the head of #244

Tartan received a push to `ci/tartan-pilot` at
`eeeb57ea88826b577f042e96f463d689726074ac`. A shared input selected
all 38 checks. Builds reports the event as a branch push. These results
establish which code ran on that branch, with no assertion about a
fork, a manual start or the rollout of the candidate pilot.

| Project | Run | Attempt | Tests passed | Bundles |
| --- | --- | --- | ---: | ---: |
| rawkode-academy-platform-youtube-control | run_01maqbwscps4jwxjrkhvzm2fzn | att_01maqbwscq7539831dwxegre31 | 27 | — |
| rawkode-academy-platform-youtube-sync | run_01maqbwsd78hahxbt2r6qja1dt | att_01maqbwsdagczjsnd6qg99adnn | 87 | — |
| rawkode-tools-mcp | run_01maqbwse6rkqmp4yvtw5yfmsr | att_01maqbwse7kxsrn1xx9m2hzzke | 33 | — |
| academy-service-checks | run_01maqbwsb1c3zqzxvsbprhxwjm | att_01maqbwsb43f0av22y8gqwpjwv | 253 | 41 |

The three standalone tasks reported zero failures. All 35 service tasks
passed, with 22 test summaries and 41 completed Wrangler dry runs.
`people` reported seven tests and one bundle. `people-biographies`
reported six tests and one bundle. Both task exits were successful.

## Before removal

For each retained row, link an affected pull head (including fork approval
and isolation), a relevant manual start where the original had one,
failure and recovery, and an unrelated change. The `check` pipelines use
neither a deployment environment nor production credentials. Verify that
boundary on the actual attempts. An identity for an attempt must confer no
access to deployment secrets. A no-work result can verify exclusion only.
Check status visibility at the exact pull revision before changing provider
selection. Keep deployment, monitoring and manual operational tasks distinct.
