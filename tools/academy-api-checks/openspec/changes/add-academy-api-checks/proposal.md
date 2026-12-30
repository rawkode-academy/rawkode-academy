## Why

The website build reads its lists from the public gateway at `https://api.rawkode.academy/`. It already fails on a GraphQL `errors` member and on `data: null` (`website/src/lib/live-content/gateway.ts:100-113`) and then serves the last good copy. It does not fail on a list that is missing, empty or far too short:

- `store.ts:100` turns a missing or null list into an empty one (`data[root] ?? []`) and caches it.
- The hourly change check (`change-detection.ts:218-221`) only requires that the answer is an array. An empty array passes.
- Nothing under `tools/` or CI queries `getAllVideos` or `allPeople`. `academy-service-checks` checks schemas and bindings, and `website-deploy-monitor` checks that a deploy happened.

So a platform service that starts returning `[]` (a wrong D1 binding, a bad migration) rebuilds the site with no videos and no alert.

[Kurlo](https://kurlo.dev) is a free, MIT-licensed API client that saves requests as YAML in the repository. Its command line, `kurlo run`, runs them with JavaScript checks on the response. This is a first, deliberately small use of it.

## What Changes

A new project, `tools/academy-api-checks`, holds one Kurlo workspace with two read-only requests and one task, `cuenv task check`. No secrets.

| Request | Query | Fails when |
| --- | --- | --- |
| Videos | `getAllVideos { id slug }` | the list is missing, shorter than `minVideos`, or has a repeated id or slug |
| People | `allPeople { id }` | the list is missing, shorter than `minPeople`, or has a repeated id |

The floors are `minVideos` and `minPeople` in the Production environment file. Moving a floor is a one-line change to a YAML value, not to a script. Both fields are the ones the website's own queries select, and the queries select nothing else, so they cannot fail on data the site tolerates. A GraphQL `errors` or null answer also fails the request, and the failure shows the gateway's error message.

Kurlo is not in nixpkgs, so the project's own `flake.nix` builds it from the npm release binary (`@kurlo/<platform>@3.4.0`, a static Go executable) pinned by sha512 integrity. There is no shared flake, because nothing else uses it.

### Evidence so far

Run locally in the project's dev shell, with `kurlo` 3.4.0 built by that flake:

- Against a stub gateway with good data: 2 requests, 4 of 4 checks pass, exit 0.
- Same stub with an empty people list and a repeated slug: both requests fail with the check named, exit 1. With `--var minVideos=5` and two videos, the Videos request fails.
- Against the real gateway: **not run.** The build sandbox blocks `api.rawkode.academy`. The real list sizes, and so the right floors, are unknown.
- `cuenv task check` is not run. `cuenv sync -A` was run by the reviewer and adds an entry to `cuenv.lock`. The implementation will include that change.

## Capabilities

### New Capabilities

- [`academy-api-checks`](specs/academy-api-checks/spec.md) — Fail when the gateway's video or people list is missing, too short or has repeated ids.

## Open decisions

1. **Why Kurlo and not a bun task.** The review recommends a bun task: about 30 lines with a unit test, no flake, no young dependency, no JavaScript inside YAML. Suggested, if David wants the Kurlo trial: keep Kurlo and run it by hand, for the saved YAML requests that also open in its desktop client. If the trial adds nothing over a task, the replacement is one file. The cost is a young dependency: the npm package was created on 2026-10-06 and has 32 releases, from one repository.
2. **Floors.** Suggested: ship at 1, which catches an empty list. After the first live run, set each floor to about 90% of the live count, in the same pull request that adds the pipeline.
3. **Running on Tartan.** The review found a real problem for Kurlo here: the `monitoring` environment allows only four hosts, and `website-deploy-monitor` says a flake dev shell cannot build there. This flake build needs github.com, cache.nixos.org and registry.npmjs.org. A bun task like `website-deploy-monitor` has no such problem. Suggested: a later pull request, and it first has to show that an environment can build the shell, or the check becomes a bun task then. A pipeline's environment only works once it is on main, and it needs an environment allowing `api.rawkode.academy`, preferably its own minimal one like `monitoring` rather than `site-build`. Start with `manual: true`, then a schedule once a manual run passed. Alerting follows `website-deploy-monitor` (a scheduled run that exits 1, with `scheduleIssues` opening the issue).
4. **More lists.** Suggested: none until this has caught something or been proven to be noise.

## Impact

New files only, under `tools/academy-api-checks/`. No runtime, deployment or secret change. `cuenv sync -A` adds a `[runtimes."tools/academy-api-checks"]` entry to `cuenv.lock` in the implementation pull request. It also adds ten unrelated entries, and only this project's hunk will be committed. The change will be announced before it is pushed. `bun.lock` is untouched.
