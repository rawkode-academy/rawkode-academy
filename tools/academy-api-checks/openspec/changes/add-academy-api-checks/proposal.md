## Why

The website build reads its content from the public GraphQL gateway at `https://api.rawkode.academy/`. When a platform service returns an error, an empty list or a half-resolved relation, the build still gets a 200 from the gateway. Nothing checks the answers today.

[Kurlo](https://kurlo.dev) is a free API client under the MIT licence. It saves requests as YAML in the repository, and its command line (`kurlo run`) runs them with JavaScript checks on the response. This is a first, small use of it.

## What Changes

A new project, `tools/academy-api-checks`, holds one Kurlo workspace and one task, `cuenv task check`. The task sends five read-only queries to production and checks the answers. It needs no secrets and nothing in Cloudflare changes.

Kurlo is not in nixpkgs. A shared flake, `flakes/kurlo`, packages the pinned release binary from npm (`@kurlo/<platform>@3.4.0`, MIT, static Go executable, sha512 integrity in the flake). The project's own `flake.nix` uses it, as other projects use `flakes/node`.

### The queries

Each query is the website's own root field (`website/src/lib/live-content/queries.ts`) with only the fields the checks read. Relations ask for `name`, which the website's own queries leave out (they select only `id`). `Person.name` and `Show.name` are non-null, so a guest or show that cannot be resolved makes the gateway return a GraphQL error and null the data above it. The `errors` check catches that, and the failure shows the gateway's message. It will not name the video, because the data is null by then.

| Request | Query | Checks beyond "200 and no `errors`" |
| --- | --- | --- |
| Videos | `getAllVideos { id slug title publishedAt guests { id name } episode { code show { id name } } }` | at least 1 row; ids unique; slugs unique; `publishedAt` parses when set; guests and episode shows resolve (through `errors`, see above) |
| Shows | `allShows { id name }` | at least 1 row; ids unique |
| People | `allPeople { id name }` | same |
| Technologies | `allTechnologies { id name }` | same |
| Changelog | `allChangelogEntries { id title date type }` | at least 1 row; ids unique; dates parse |

Kurlo exit codes are 0 for pass, 1 for any failed check or request, and 2 for a workspace problem such as an unknown environment.

### Evidence so far

Run locally with `kurlo` 3.4.0 built from `flakes/kurlo`, in the project's dev shell:

- Against a stub gateway returning good data: 5 requests, 22 of 22 checks pass, exit 0.
- Against the same stub returning an error, an empty list, duplicate slugs and a bad date: 4 of 5 requests fail with the check named, exit 1. The stub does not imitate a federation error for an unresolvable guest, so that path is unproven.
- Against the real gateway: **not run.** The build sandbox blocks `api.rawkode.academy`. The minimum row counts and the relation checks are therefore unproven against live data.
- `cuenv` is not installed in the sandbox, so `cuenv task check` and `cuenv sync -A` are also not run.

## Capabilities

### New Capabilities

- [`academy-api-checks`](specs/academy-api-checks/spec.md) — Query the public gateway for the content the website builds from and fail when the answers are wrong.

## Open decisions

1. **Where it runs first: by hand only.** Suggested: `cuenv task check` locally now. A Tartan pipeline comes in a second pull request, because a pipeline's environment only works once it is on main, and `tartan.cue` is read from main only. That pipeline needs an environment that allows `api.rawkode.academy`, with `manual: true` first and a schedule once a manual run has passed.
2. **Minimum row counts.** Suggested: 1 now, then set each to a little under the live count after the first real run, so an emptied list fails.
3. **Relation checks.** Suggested: keep the `name` selections. The first live run should confirm that a clean gateway returns no errors for them. If it doesn't, drop the selections rather than loosen the `errors` check.
4. **Kurlo's maturity.** The npm package was created on 2026-10-06 and has 32 releases since. Suggested: accept, because the YAML is plain text and the checks are JavaScript, so moving to another runner means rewriting one task. The version and hashes are pinned in the flake, so an update is a deliberate change.
5. **More requests later.** Suggested: courses, learning paths and supporters next, then mutations never.

## Impact

New files only: `tools/academy-api-checks/`, `flakes/kurlo/`. No runtime, deployment, secret, `cuenv.lock` or `bun.lock` change. `cuenv sync -A` may add generated files for the new project, to be committed with the implementation.
