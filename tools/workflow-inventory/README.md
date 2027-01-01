# Leaving GitHub Actions

[The inventory](inventory.tsv) keeps one row per original workflow. The baseline is
Tartan main at `ea2d2ec2f3f63b0d4b411979ad153917fff3bdeb` on 25 December 2026.
Of 164 files, 149 come from cuenv and 15 are hand-written. Dern, Sough and
Tartan have left with 20 of them, and the other 144 are retained.
The GitHub mirror receives main and tags. Its pull requests do not drive reviews
on Tartan.

Run these commands from the repository root after `cuenv sync -A`.

```sh
bun tools/workflow-inventory/check.ts
bun test tools/workflow-inventory/
```

The check compares every file, including new non-YAML files, with the inventory.
The tests pin the sorted list of original names. Preserve those rows after
removal. Only change a source fingerprint after reviewing the workflow diff.
Inspect the full original selectors, per-job permissions and pinned actions
with `git show ea2d2ec2f3f63b0d4b411979ad153917fff3bdeb:.github/workflows/FILE`
in a clone that has the baseline commit.

## How to read a row

- `owner` follows CODEOWNERS. @rawkode owns CI and all environment definitions.
  @icepuma also owns the Studio sources.
- `project` identifies the workload. `trigger` includes UTC schedules, branches
  or tags, event types, manual input names and path filter counts. `runner`
  expands the original runner matrices. `dependencies` summarises job needs,
  actions, tools and the original cuenv pipeline where applicable.
- `permissions` is the union across jobs, never a grant for the replacement.
  `credentials` lists references, environments and OIDC use. A contributor
  can mention several identity variables and choose just one. Do not issue
  those grants to branch or fork jobs. The exact identity policy lives in
  `infrastructure/bootstrap` and the project CUE. `artifacts` lists uploads.
  `result` covers other outputs, including changes to live services.
- `target` is the proposed project and pipeline. When citing native work,
  name each selected task in parentheses, including a single task.
  A proposed target alone does not establish that a pipeline is installed.
  `PR` includes related or blocking work. A dash means none recorded.
  `evidence` points to notes below until actual native execution is available.

## What was verified

The forge applied the baseline configuration and discovered 80 projects, with
12 native pipelines across six projects. The production environment reported
these last passed default runs. They precede the baseline and none replaces
one of the original 164 files.

| Project | Commit | Run |
| --- | --- | --- |
| rawkode-chat | 5bb4e928a4f2a70cb22dbc19bf632de251fb03eb | run_01maprtje7xv8b4h788q9s8k10 |
| rawkode-tools-star-catcher | 5bb4e928a4f2a70cb22dbc19bf632de251fb03eb | run_01maprtjg0ejwvvatbw08ek7fm |
| rawkode-tools-telemetry-collector | 78827e017430c0dce318113d98a58dd10f07cf9c | run_01mapx1t3z57vrfmfr2acm9e1g |

At the baseline those three reported `passed_no_work`. Knip ran
(`run_01mapz04nf67s7a7b02zrxdnqg`). The login check reads a test sentence.
Telemetry summaries are maintenance. Neither is a deployment.

- `local-235` refers to #235 at `8338adf36d5ce2f526b2a224a5803991b79c64ed`.
  The draft reports five game builds and local migrations. Its native
  `tartan/test` check does not run that deployment.
- `local-236` refers to #236 at `80c4caa488800401bf142c4358bd904c0c4be6dc`,
  based on #235. The draft reports 29 services, 35 Worker bundles and local
  migrations. Its first main run would select all 29. Eleven other platform
  services have separate tasks. Neither draft migrates the pull request checks.
  In cuenv dry runs at this head, neither group selected its sample service
  (`share-cards` or `shows`) for changes to the service's workflow, package
  manifest, parent `env.cue` or Academy `env.cue`. A change to the service's
  own `env.cue` selected only that service. Preserve the four rich-text
  consumers too. Manual runs selected all five and all 29 services.
  Keep the single-service operation isolated from the
  deployed baseline for the whole group. Prove safe first-run selection
  and rollback independently before activating either group.
- `module-226` refers to #226 at `b12f0f36b93202d9e955aa3d47f24c7c32cad93a`.
  Its rehearsal identified two missing historical modules, Cuenv Build 0.4.0
  and Pulls 0.2.0. Recover original bytes or resolve provenance before a real
  handoff. #167 enables a different repository, cuenv/monorepo.
- `pin-188` records the reviewed changes in
  `18fbd3dc4cd7048f9cebb899d87c67d2b8c8cc7d`. Integration and e2e now
  list the Rust formatter settings and Tartan UI schema for push and pull
  requests. The mirror GitOps job waits for the pilot job and resolves
  `ci-pilot:latest` to a digest for the deployment. That dependency alone
  proves neither a new pilot build nor a cold pull. The comparison under
  #162 is for tests only. Never use it to skip a deployment.
- `collection-51812440213` records the [25 December collection failure](https://github.com/rawkode-academy/rawkode-academy/actions/runs/51812440213/job/160180346858).
  Setup passed but the key was empty and all 20 requests returned HTTP 429.
  No performance measurement resulted. Verify a protected credential and
  collect both mobile and desktop samples for all ten pages on the native
  09:00 UTC schedule. Report acquisition failures separately from regressions.
- At the baseline, cuenv 0.94.0 with the pinned v0.92.0 schema left every
  workflow unchanged but added two missing runtime entries to `cuenv.lock`
  for Google Play and login-check. At `04576a1` sync also adds infrastructure
  entries for backups and Sough and drops both old application paths. A
  clean-sync check needs that drift resolved.

## Applied native checks

At `e5b1373510702c896d875dcdd9841d2ddbfaa159` on 27 December, the
inventory links [native checks](native.md) to 49 retained workflows.
These cover 42 services, Identity, two Arcade workflows, DNS and three
standalone checks. All 147 workflows remain. The three additional
Worker bundles are dry runs and have separate deployment gates.

At 11:21 UTC, Tartan had applied 24 native pipelines across 15 of the
83 discovered projects. No builds were active. At that revision three
main pipelines executed tasks and passed. Nine reported no work. No
production deployment was recorded for this revision.

### Earlier observations

The main runs for #245 and #248 covered 38. A repeat on #244 filled
two gaps in those task logs. The seven additional checks from #260
ran on its exact branch head. The first main attempt was superseded.
A later main push at `9881a10` ran all 42 service tasks. Each
`run_id@sha` documents only the trigger in that attempt. Read the blocker
and removal fields before claiming parity.

At `697a33f246cdff71e99496128aee35a56309cc65` on 26 December,
the applied configuration and project discovery matched main. There were
83 projects and 22 native pipelines across 14 projects, including manual
pipelines. No builds were active at the time of observation. These counts
do not establish which workloads have been deployed.

Of the 147 retained files, only `tartan-container.yml` changed since
`18fbd3dc4cd7048f9cebb899d87c67d2b8c8cc7d`. In #226
(`a622d16`), the module job now checks first-party pins with anonymous
access after publishing and before GitOps. Its triggers, job dependencies
and permissions are unchanged. Retain the workflow during the standalone
Tartan handoff.

- `release-276` records `tartan-release/rehearsal` on
  `c959d31e770d72fc62b7fd1843afc748cf84c09b`. All four tasks in
  `run_01maqxhdhfjaebmfsw2ec9w2ns` passed on attempt
  `att_01maqxhdhhgywb94nrxe8fvk16`. The Linux AMD64 forge and CLI
  manifests, configurations and layers verified independently in #240.
  The quarantined GitOps bundle reused the existing pilot. Only one of
  14 rebuilt module pairs matched the published bytes. This leaves the
  new runner, module provenance, other architectures, recovery and
  production rollout unproven.

## Rehearsal evidence

Each local pilot test used `cuenv ci` with
an explicit Tartan context and a clean checkout at the recorded revision.
The pilot filesystem came from the verified Linux amd64 image selected by
`sha256:80855af96ff873122bbcff67696c1a2fbccca09616f5c86e194f1060f4d74020`.
It was flattened locally with cached CUE schemas. Live HTTP checks used
the Cloud computer’s proxy and CA. These results cannot certify a fresh
Namespace VM, a deployed release, an incident transition or a schedule.

- `local-264` covers two DNS association tests on
  `b513fe5aa07146ec76681b3bb14cede7357c23c6`. At
  `9881a10accfa58be96cdf6b45a55e29a1138831a`, Tartan listed the
  check but returned an empty `ciRefs.check` for `infrastructure-dns`.
  Its manual start had no matching branch or approved pull ref.
  With `pullRequest` and `manual` enabled, declare `branch: ["main"]`
  as well. Check for `refs/heads/**`, `refs/heads/main` and
  `refs/pulls/*/checks` in the applied project map. Confirm an actual
  task on an affected head before using it as migration evidence.
  The [mirror's DNS run](https://github.com/rawkode-academy/rawkode-academy/actions/runs/51868341355/job/160359220706)
  reported no infrastructure changes. It did not run the Tartan check.
- `local-239` refers to #239 at `891d145a48d7690241535e4e536d769968829dd5`.
  The fixture pipeline exercised 11 CWV tests. A missing PageSpeed key
  reports collection failure and 0/20, separate from a measured regression.
  A real approved key and a complete scheduled run are still required.
  At `3ecfa01e6648336f5dc873e76d0f181112338ea8` all 12 tests passed,
  including the dedicated PageSpeed host. The credential, egress and
  complete scheduled measurement are still outstanding.
- `local-240` refers to #240 at `442bff6cba849a92eea49dbccb2e1dd595a00402`.
  The local drill restored the baseline with no remote and tree
  `c6f28508ac59f990f87e6b9342018b60520b3cc3`. It verified both Linux
  architectures of `sha256:32b10f649715bbeac506a51e276192b3472f291501272217ef5abdc90b90ab7d`
  and the existing pilot. The two modules in #226 were also missing in the
  forge registry. A replacement pilot must be built without GitHub Actions,
  verified at its immutable digest, pulled on a fresh VM and identified in
  an executed attempt. Exercise disaster recovery on an isolated cluster
  with the forge unavailable before changing the live runner or Flux source.
  The follow-up at `783551f45ba9d241472ebe06ecb00fff2b1363f1` exercised
  the old pilot's bootstrap offline. The public catalog at #188 yielded 67
  of 69 packages. All 201 descriptors matched their digests. In a Linux
  namespace with only loopback, CUE mirrored them into an empty registry.
  All 237 tag, digest and blob checks matched. Fresh consumers evaluated
  62 extension IDs and versions, two type packages and three cuenv schemas.
  Nine public repository settings matched. Both gaps failed to mirror.
  No guest code ran. Review private, rollback and backup pins and require
  original release provenance before changing either historical entry.
- `local-241` refers to #241 at `baf7f7eb413574d1a69f218478659bf1f6e360d0`.
  Fixture checks and live updates, sync and analytics passed. The separate
  reconciliation task reported three persistent discrepancies on 25 December
  2026 as did the public endpoint. No issue was opened. Exercise controlled
  failure, repeated failure, recovery and quiet cases before cutover.

The replacement configuration is read from the applied default branch.
Draft checks for `knip/check` or `tartan/test` do not activate these
pipelines. Review the mirror’s remaining triggers before integration.
In particular a new runtime in `cuenv.lock` can cause existing infrastructure
applies and Tartan publication.

## Conditions for removal

1. Compare the reviewed CUE tasks with every original event, path, input,
   runner architecture, dependency, approval, permission and result. Check
   both a matching change and an unrelated one. Retain explicit manual runs
   and schedules. Change the cuenv provider selection when retiring generated
   workflows so a fresh sync cannot recreate them.
2. In Tartan Builds verify the exact project, pipeline, source ref, full commit
   and attempt. Inspect the report for executed tasks. A green unrelated
   check, a skipped run or a local build cannot prove parity. Exercise fork
   isolation, failure and recovery with no production credentials in PR code,
   caches, logs, state or artifacts.
3. For a release or deployment, record the isolated rehearsal, owner's
   approval, live revision, health check and rollback evidence in its PR.
   For the forge, rebuild from an independent checkout, restore a pinned
   runner, verify both architectures and modules and recover the GitOps
   bundle while Tartan is unavailable. Confirm registry egress and a fresh
   Namespace attempt pulling the replacement pilot by digest on a cold VM.
   Publication and cached runs cannot establish this.
4. Record the successful native attempts in [native.tsv](native.tsv).
   Keep the original row, set the actual target and PR numbers and list
   the corresponding `run_id@full_sha` pairs separated by commas. Include
   the exact task in parentheses after each pipeline. For example,
   `rawkode-tools-mcp/check (standalone)` identifies the check even when
   only one task ran. A different task cannot fill its place.
   Only after review, clear the blocker to `-` and set removal to `removed`.
   The audit matches the recorded project, pipeline, task and source revision.
   A pull check needs a non-`main` topic branch push or an approved proposal
   under `refs/pulls/*/checks`. A raw proposal head does not prove approval.
   The audit also checks for a schedule, manual start, release tag or main
   push where applicable. Humans verify the exact
   event, path and input coverage, identity, platform, recovery, approvals
   and results in the original records. Re-run sync and the audit in a
   clean checkout and then recheck canonical main.

Two other ways out exist, for a project that leaves this repository:

- `moved` lists runs as `group/repository:run_id@full_sha`, from the
  repository the project lives in now. Record each distinct successful
  attempt in [moved.tsv](moved.tsv). The audit matches every cited run
  to its revision and target. A run may cover more than one former
  workflow, but only one pipeline. It certifies no commit here.
- `loss-accepted` has no target. Its evidence names a note below, with what
  is no longer tested or built, who accepted that, and when. Begin the
  bullet with the evidence name in backticks and the phrase
  `covers workflow.yml.` using the exact filename.

## Projects that moved

[Dern](https://code.rawkode.dev/applications/dern) and
[Sough](https://code.rawkode.dev/applications/sough) have their own
repositories since 24 December 2026, with their history. Two things differ
from the workflows here. Google Play releases start by hand in Builds, on
main only and always to internal testing: a push no longer releases, and
there is no choice of track or status. Sough's Android check no longer keeps
the debug APK and test results.

The [26 December follow-up](moved.md) records the attempts behind the
14 moved rows, the latest Play runs and the remaining gaps. The three
accepted losses remain separate. No monorepo workflow has yet been
retired on proof of an equivalent native run here.

[Tartan](https://code.rawkode.dev/tartan/monorepo) has its own repository
since 26 December 2026, with its history, its release and its recovery
tools. It has served the live forge since 27 December at 14:54 UTC. Two
things differ from `tartan-container.yml`. A release starts by hand and
stays in Tartan's own registry. It builds for Linux on x86 only: on
25 December David Flanagan (@rawkode) accepted losing ARM, macOS and
Windows. The last images and `tt` downloads from here stay on GitHub.

## Accepted losses

David Flanagan (@rawkode) chose "Remove both" on 25 December 2026, asked
whether to remove both folders with these three named as lost.

- `loss-dern-cli-release` covers dern-release.yml. Nothing builds the `dern`
  command for release twice to compare the results, or publishes it with
  checksums, an SBOM and signed provenance. No `dern-v*` tag was found, so it
  seems never to have published. A first release needs a new job.
- `loss-dern-ios` covers dern-ios.yml. No machine compiles or tests the Swift
  app. Linux still checks that the generated bindings match. He had chosen
  "Move without iPhone checks" on 24 December.
- `loss-dern-emulators` covers dern-androiddevices.yml. The daily run on
  emulators has no schedule. The pipeline `android-devices` in the new
  repository starts by hand and had not passed on Tartan by then.
- Website PR preview URL publication from `rawkode-academy-website-pullrequest.yml`
  (`deploy.preview`) is retired ahead of native Tartan preview publication so
  PR checks run without production credentials; build, typecheck, and bundle
  verification remain covered by `academy-service-checks/website (site-website)`
  (`#355`).
- `loss-observability-collector-infra-plan` covers rawkode-tools-observability-collector-infrastructure-plan.yml. Local `cuenv infrastructure plan` replaces the retired GitHub Actions PR plan workflow because `read_only_identity` has no CI OIDC login; live apply runs on `main` via approval-gated `rawkode-tools-observability-collector/infrastructure-apply` (accepted by @rawkode on 2027-01-01).
