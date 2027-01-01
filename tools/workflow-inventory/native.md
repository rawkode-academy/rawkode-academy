# Native execution evidence

Look up these IDs in Tartan Builds for `rawkode-academy/monorepo`. Confirm
the head, event, attempt, selected tasks and exit codes. The first runs were on main on
25 December 2026. The repeat runs used a branch head. Each had an assigned
runner instance.
These are check results only. Existing GitHub deployments stay in place.

[The attempt table](native.tsv) records the successful runs cited directly
in the inventory and later verification runs. For each, match the Builds run
and task views by attempt ID. Require an assigned runner, a completed run
and attempt, both passed, and exit code zero. Record only selected workload
tasks with a passing state, exit code zero and complete evidence. Leave
out checkout, cuenv, setup and the two gaps described below. The table
contains no runtime inputs, machine IDs, login material or log output.
A recorded `latest` is the configuration of that run. It cannot establish
which digest was pulled. A digest alone cannot prove a fresh download.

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

## Pilot pin after #188

The [mirror release](https://github.com/rawkode-academy/rawkode-academy/actions/runs/51893159056)
at `18fbd3dc4cd7048f9cebb899d87c67d2b8c8cc7d` published the following
artifacts. The verified Flux bundle contains this runner pin.

| Artifact | SHA-256 |
| --- | --- |
| Flux | `c0feee2662efcbb5cfecc92c67527d88c5c42c95fb1e99dea8b8075779670f9e` |
| Pilot | `e35ff9e0e5d575d4fbb739f70952bfb66fb8e672727049c55bb472b0c3ce368e` |
| Linux AMD64 | `c9151f076d8c5f20be84a977b2de8dcea9b64d8d899b26b1af035801fb75c4fb` |

An anonymous pull verified 13 layers totalling 3,417,221,864 bytes.
The bootstrap, cache helper and cuenv binaries matched the previous
pilot byte for byte. Tartan recorded this new digest and cuenv 0.94.0
on the following branch push at `b60b6b4a6bd0e64a664dce70a43489959f795798`.
Each attempt had a runner assigned, executed its tasks and exited zero.

| Check | Run | Attempt |
| --- | --- | --- |
| Knip | run_01mar9a7gb9bgnxtxh225mpaks | att_01mar9a7gcnmz457b9h5m40baz |
| YouTube Control | run_01mar9a7hmkz84fw3rcyan2k77 | att_01mar9a7hngbhevz0ten25s906 |
| YouTube Sync | run_01mar9a7j3v0ff0224bkxdyfbn | att_01mar9a7j5aca38t8gwsa3ttkr |
| Tools MCP | run_01mar9a7jd03dct4zk0jw0dy4s | att_01mar9a7jhpjhj16q3t40vphfb |
| Academy service checks | run_01mar9a7ey9e4kmc0eaf38wcx9 | att_01mar9a7f212j7zh1w230cht1e |

All 42 Academy service tasks passed after checkout, cuenv and workspace
setup. Their individual logs report 372 passing tests and 43 complete
dry runs. This proves that a mirror-built runner pin is in use. The
attempt records do not establish whether the image was cached. Still
require an independent build, a cold Namespace pull with registry and
blob egress evidence, and an off-forge recovery and rollback drill.

The sixth run on the same head and digest failed. In `tartan/test`
run `run_01mar9a7k086sm3qf66vcps5x3`, attempt
`att_01mar9a7k1ycgs9xv9e7d3pya7`, Rust, extensions and docs passed.
The design system browser suite in `web` reported 51 passes and one
failure at `keyboard.spec.ts:142`. Playwright reported that the forced
click was outside the viewport. The change touched only OpenSpec files.
The other five successes do not establish a green branch.

## Rechecks on 26 December 2026

- At `2f9376bb52ee42c7916611727608a8c97ba5e9ef` on #299,
  `run_01mar32cveffp1szaf313n3pmk` ran 42 service checks, including
  65 migrations on 33 fresh local D1 databases. Existing data, production
  migrations and rollback still require separate verification.
- At `9ca97d9c91dc45ed6c7cd3db4ec69e18afa846b4` on #301, Builds
  recorded the pinned pilot above. The three standalone tasks and all
  42 Academy tasks passed. The task logs for
  `run_01marbfn53r3sxmf5nc32z2amt` confirm 372 tests and 43 dry runs.
  All four were branch pushes. Neither these nor the earlier main runs
  prove approval and isolation of a pull from a different repository.

## Earlier branch run on #244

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

## Seven more Workers on #260

The branch push to `ci/academy-worker-checks` at
`1cbe0b8c49a80162ec00f8edb9c0cc862e60c3f9` ran
`academy-service-checks / check` in
`run_01maqrpmdr1490bjc7n2xphfq4`, attempt
`att_01maqrpme3vw6h8z7qj5er2f9v`. All 42 selected tasks passed.
Across the whole job, 24 Bun summaries account for 277 tests and
four Vitest summaries add 95 more, for 372 tests. The initial
count of 277 omitted Vitest. There were 43 completed Wrangler dry
runs. The table lists only the seven added tasks.

| Task | Passing tests | Other checks |
| --- | ---: | --- |
| collaboration-publisher | 9 Bun | TypeScript |
| email-service | no suite | Worker dry run |
| image-service | 16 Vitest | Astro build |
| notifications | 13 Vitest | TypeScript |
| studio-recording-ingest | 37 Vitest | TypeScript and Worker dry run |
| video-thumbnails | 29 Vitest | TypeScript |
| video-updates | 15 Bun | TypeScript |

Tartan merged #260 at `0dd0571b8e60fadb8bee76443521b435a8292402`.
The corresponding main run `run_01maqsan4ew17sv851drda12m0` was
superseded in the queue without an assigned instance. It provides
no execution evidence. The branch ran without remote migrations or
a production environment. Video Processing still needs a separate
container build. This run predates the local D1 rehearsals.

## Full main run after #260

A later push to `main` at `9881a10accfa58be96cdf6b45a55e29a1138831a`
ran `academy-service-checks/check` on the installed runner. Run
`run_01maqvcw87barhxv0h8jnz8e6m`, attempt `att_01maqvcwad694h1rx7d21mbrrd`,
passed checkout, cuenv, the workspace and all 42 service tasks. The
individual task logs confirm 372 tests and 43 completed dry runs.
The aggregate cuenv log repeats task output and is excluded from the
counts. No credentialed deploy or D1 migration ran in this attempt.

## Main and topic branches on 26 and 27 December

The table links each main run to the exact commit that Tartan checked.
Use `native.tsv` for the full SHAs, selected tasks, runner digests, branch
attempts and completion times. All events in this section were pushes.

| Scope | Main run | What passed |
| --- | --- | --- |
| DNS #268 | [`run_01mat7pwpq6sn5n0hemhh4ymk1`](https://code.rawkode.dev/rawkode-academy/monorepo/-/x/cuenv-build.tartan.rawkode.academy/run_01mat7pwpq6sn5n0hemhh4ymk1) at `cf7fec96` | `checkAssociations` ran after the branch and pull ref fix. |
| Arcade #354 | [`run_01mavj4nn3e5krkjxm19rksr63`](https://code.rawkode.dev/rawkode-academy/monorepo/-/x/cuenv-build.tartan.rawkode.academy/run_01mavj4nn3e5krkjxm19rksr63) at `03149c7d` | 58 and 110 Bun checks, 116 Vitest cases in 17 suites and 16 Chromium scenarios. |
| Services #353 | [`run_01mavjgnackvqvzqjnerr4wmx2`](https://code.rawkode.dev/rawkode-academy/monorepo/-/x/cuenv-build.tartan.rawkode.academy/run_01mavjgnackvqvzqjnerr4wmx2) at `8389cd5a` | All 42 named service tasks ran after the selector change. |
| Leaderboard #349 | [`run_01mavjwz256kn02d4pvs9jxdr0`](https://code.rawkode.dev/rawkode-academy/monorepo/-/x/cuenv-build.tartan.rawkode.academy/run_01mavjwz256kn02d4pvs9jxdr0) at `0aedad45` | Only `leaderboard` ran, with one D1 test and two Worker dry runs. |
| Identity #348 | [`run_01mavkb1v53pr59p2hcy7t9jr6`](https://code.rawkode.dev/rawkode-academy/monorepo/-/x/cuenv-build.tartan.rawkode.academy/run_01mavkb1v53pr59p2hcy7t9jr6) at `e5b13735` | The 42 services and `identityFlake` ran. Identity passed 26 tests and built with zero reported errors. |

The three standalone checks also ran on `4a1dca75`. The main and
topic branch attempts for DNS and Arcade each selected one task.
Filtering a pipeline down to one task can produce the same count, so the
inventory checks the task name on every cited attempt. The two Arcade
workflows share `validateLinux`. An approved external pull and a manual
run are still separate requirements. Keep Arcade deployment on hold.

### Worker bundle checks after #357

The first main run after #356 failed during cleanup of read-only CUE
modules. The repair passed in branch run [`run_01mav973h7psaby83ctgmb1vsv`](https://code.rawkode.dev/rawkode-academy/monorepo/-/x/cuenv-build.tartan.rawkode.academy/run_01mav973h7psaby83ctgmb1vsv)
and on main in [`run_01mavh6zpm7wrwz8c4s2ea50kj`](https://code.rawkode.dev/rawkode-academy/monorepo/-/x/cuenv-build.tartan.rawkode.academy/run_01mavh6zpm7wrwz8c4s2ea50kj) at `496f72db`.
Each executed Link, Collector and Transcriptions, including three Link
tests, 41 Collector tests and three dry runs. These two entries in
`native.tsv` are validation records only. Do not use them to certify
the corresponding deployment workflows. The digest on the attempt
does not show whether the runner image was already cached.

## Monitors on 29 December 2026

The GitHub monitor workflows for video-updates, youtube-sync and
youtube-analytics are replaced by Tartan pipelines that exit 1 on a problem,
so that Tartan opens and closes issues itself. The forced-failure test is
Tartan issue 2185: the 03:23 UTC scheduled run of the video-updates monitor
failed (`run_01mazx5bbw5rdg5vg2jqek0gy6`) and opened it, and the 06:23 UTC run
passed (`run_01mb07et5dfmrr45g0b5v28pek`) and closed it. Each pipeline has a
scheduled and a manual passed run in `native.tsv`. Schedules are slower than
the original workflows (video-updates every three hours, youtube-sync every
six, analytics once a day) because the sources change that slowly. The first
manual drift run failed on the previous day's reconciliation, which predated
the three-day lag fix, and is not recorded.

## Website deploy

Production website deployment is split across two Tartan pipelines in
`tools/website-deploy/env.cue` that share `tasks.deploy`:
`rawkode-academy-website-deploy/deploy` handles `push(main)` and `manual`
deploys, while `rawkode-academy-website-deploy/daily` runs the `17 5 * * *`
UTC schedule and `manual` starts. Keeping `daily` separate ensures unrelated
`push(main)` commits never overwrite its check row with `passed_no_work` or
auto-close a scheduled failure issue.

The first post-cutover `push(main)` deploy after #447 landed at
`19363aec080964f2b5269004afda5c7b47b1b2c9` in
`run_01mb6pynkww9gefdszpg6gwkgr`, attempt `att_01mb6pynkzwz17mrkws9rr157x`
(`2026-12-31T19:02:12.165Z`). Tartan recorded the run and attempt as `passed`
with `exit_code: 0` and summary `1 task(s) passed`. In the task-stream view,
`gaps` is `0` (`incomplete: false`, `missing_lines: 0`), but `finished` is
`false` and both `tartan:cuenv` (3,276 lines) and `deploy` (3,267 lines)
remain `running` with no recorded duration, task exit code or runner memory
summary. The `deploy` log records `Uploaded rawkode-academy-website`,
`Deployed rawkode-academy-website triggers`, Worker Version
`d1d5453f-eee5-482a-a28e-10856bb4442d` and Wrangler's telemetry line before
stopping prior to the cache-purge line and task-completion events. A manual
`rawkode-academy-website-deploy/daily` run on the same commit
(`run_01mb6qsxn0tdahemrf19nms87j`, attempt `att_01mb6qsxn0qqvefswkhbpmddjg`,
`2026-12-31T19:12:03.972Z`) completed with `finished: true`, `exit_code: 0`,
`oom_kills: 0`, `gaps: 0`, `minimum_available_kib: 4586356`, Worker Version
`7e37e48c-9d38-4615-9cc1-29a38c93f130` and cache purge
`generation: 1798744272204`.

The first post-cutover scheduled runs both passed with complete task streams
and are recorded in `native.tsv`:

- `rawkode-academy-website-deploy/daily`: `run_01mb7tw3kxy44nntyk6g9wj3q2`,
  attempt `att_01mb7tw3kxs1989sstb57b7k7k` on
  `3b043a242bf3065d080917a3ad010232b4547cda` (`2027-01-01T05:23:57.292Z`,
  `exit_code: 0`, `oom_kills: 0`, `gaps: 0`,
  `minimum_available_kib: 4601308`, Worker Version
  `ded71bb1-276a-433a-8a80-e0bcfb5daecc`, cache purged
  `generation: 1798780985574`).
- `rawkode-academy-website-deploy-monitor/monitor`:
  `run_01mb7wk1b2pm1wvqhps99ndjj0`, attempt `att_01mb7wk1b2bg1ywxyq61wfwfpk`
  on `193a5b4c9f0fa59656a254676304cacaebeb6c2d` (`2027-01-01T05:48:55.211Z`,
  `exit_code: 0`, `oom_kills: 0`, `gaps: 0`,
  `minimum_available_kib: 6729040`; confirmed `run_01mb7tw3kxy44nntyk6g9wj3q2`
  healthy and Tartan issue #2187 stayed closed).

## Before removal

Fork-PR approval and secret isolation (`refs/pulls/<N>/checks`, ensuring PR runs
receive no deployment environment or production credentials) are certified at the
forge and runner level rather than repeated on every workflow row. Accordingly,
`check.ts` accepts a verified non-`main` Tartan branch push
(`refs/heads/<topic>`, excluding `refs/heads/main`) as replacement evidence for
`pull_request` workflows while still accepting `refs/pulls/<N>/checks` when
present. A `refs/heads/main`-only run does not satisfy `pull_request`, and the
`push(main)`, `schedule`, `workflow_dispatch` and `push(dern-v*)` rules remain
strictly enforced.

For each retained row, link an affected branch or approved pull head, a relevant
manual start where the original had one, failure and recovery, and an unrelated
change. The `check` pipelines use neither a deployment environment nor
production credentials. Verify that boundary on the actual attempts. An identity
for an attempt must confer no access to deployment secrets. A no-work result can
verify exclusion only. Check status visibility at the exact pull revision before
changing provider selection. Keep deployment, monitoring and manual operational
tasks distinct.
