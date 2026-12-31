# Academy service checks

One Tartan job checks 42 services, the API gateway and Identity. Of those
services, 35 use `#PlatformService` to test and bundle Workers. The other
seven have individual task lists in [workers.cue](workers.cue). All 42 and
the gateway share code generation and one frozen Bun install. Identity
uses a separate checkout. Services without tests still check their bundles.
A failure in one service should leave independent services free to finish.

cuenv 0.94 can revisit a non-hermetic dependency for each selected task.
The setup records the installed revision after both commands succeed.
It checks a required local binary for each project before reusing that
install. A failed repair invalidates the completion marker. CI starts from
a fresh checkout. Tasks enter the repository or service directory so they
also work when launched from this project. Bundles use the installed CLI.

The job has no environment, cloud credentials or publishing steps. Its inputs
include the service directory, inherited CUE, shared packages, Bun and Nix
inputs and the original check workflow during migration. A service test
usually selects just its own service. A schema change also checks the API.
A lockfile or imported CUE change can run all 44 tasks. The `game-` prefix
distinguishes games from platform services of the same name.

Markdown and OpenSpec manifests (`openspec.yaml`) aren't inputs, so a push that
changes only those runs no check. The pattern is
[tools/check-inputs](../check-inputs/inputs.cue). MDX is an input. If a check
starts to read a Markdown file, name that file in the task's inputs.

The publisher depends on the ingest ready-marker contract and review
migrations. Video Updates consumes 13 services’ migrations for its tests.
Changing a game dialogue constant also checks the player phrases Worker.
Ingest bundles with Wrangler. Email uses the local cf binary with both
`--no-provision` and `--dry-run`. None of these tasks triggers a
queue, creates resources or publishes. The Docker build for video processing
and the two YouTube services have separate requirements and stay outside
this Bun workspace.

Run from a clean committed checkout. Sync the repository first, then run
the selection tests. Each scenario uses a temporary Git commit and an
explicit Tartan context. The second command runs the full check.

```sh
cuenv sync -A
bun test tools/academy-service-checks/
cuenv ci --pipeline check --path tools/academy-service-checks --all
```

When adding a service, import its project and add its name to the pipeline
and the appropriate service or Worker map. The full-selection test compares the map against the
actual service definitions.

## API gateway

The `apiGateway` task runs the API’s schema collection and composition
commands in a temporary copy. It checks that each generated schema matches
one subgraph in the gateway transport and routes to the corresponding Worker
in Wrangler. It bundles the gateway in a temporary directory with
`--dry-run`.
Run it from a clean checkout with no deployment credentials.

```sh
cuenv sync -A
bun test tools/academy-service-checks/api.test.ts
cuenv task --path tools/academy-service-checks apiGateway
```

Keep `rawkode-academy-api-default.yml`. This is only the build portion.
A trusted main or manual run still needs to prove the deployment identity,
the live bindings, a staging rollout, recovery and an approved release.

## Identity flake

The `identityFlake` task runs in `academy-service-checks/check`. It checks out
the same commit in a private directory so sync and the full root install
cannot change the Worker workspace. It checks the pinned flake, installs
the frozen dependencies with scripts disabled and runs Identity’s existing
`build` task. That tests the source, checks Astro and builds the site. Any
changes to `cuenv.lock` are reported as line counts only.

To run the task on the Linux runner, start at the root of a clean checkout
with the read-only provider cache available.

```sh
cuenv sync -A
bun test tools/academy-service-checks/identity.test.ts
cuenv task --path tools/academy-service-checks identityFlake
```

Keep `rawkode-academy-identity-flake-pr.yml` until an affected branch and
an approved external pull run all stages on Namespace without credentials.
Verify a failure, recovery and an unrelated change at their exact revisions.
Reverting this change leaves deployments and diagnostics in place.

## Local D1 rehearsal

For services with a generated D1 migration config, the check runs Wrangler
against a fresh local database before bundling. It copies only the SQL and
the required local settings into an empty directory, without any database
IDs, CLI credentials or existing state. The runner checks the ordered
migration history and SQLite integrity, then discards the directory.
The 29 generated platform services and four game services own migrations.
Content and game share cards must have neither a migration config nor a
migration directory. A new service defaults to requiring a database.

To investigate a failure locally, use the same locked workspace install
as the check. After code generation, change into the service directory
and run the following command.

```sh
bun "$(git rev-parse --show-toplevel)/tools/academy-service-checks/migrations.ts" migrate
```

A passing check shows that the migrations can create a fresh local schema.
Existing data, the online migration, restoring a backup and rolling back
a release require separate evidence before the deployments in #235 and
#236 can replace their GitHub workflows.

## Cutover

Keep all existing generated checks while validating this pipeline on the
applied branch. Record the exact attempt, revision, task list, test and
bundle results on Namespace. Include a service-only edit, shared input,
unrelated change, manual run and an approved external pull request. Verify
that failure is visible on the same revision, credentials are absent and
the complete run fits the runner's CPU, disk, memory and time limits.
A no-work result cannot prove execution. The games and platform deploy
proposals in #235 and #236 are separate from these checks.

## Site checks

The separate `sites` pipeline uses the repository's existing Nix runtime,
without changing the application pipelines or triggering a deployment.
One runner installs the frozen Bun workspace for the selected checks.
It disables install scripts and reuses the install only in this checkout
at this revision. A failed repair invalidates the marker. [sites.cue](sites.cue)
reads the checked-in project commands and allows only the following scripts.

| Task | Project | Package scripts |
| --- | --- | --- |
| site-design | Design system | check |
| site-dev | Rawkode.dev | check preview bindings, replay local migrations, build, bundle locally |
| site-klustered | Klustered | check, build |
| site-studio | Studio | check, test, build, deploy:dry-run |
| site-website | Academy | shell, interaction and SSR tests, build, local Worker bundle |

The Academy website runs with Bun and Node from the root flake (its D2 diagrams
are pre-rendered SVGs on the content CDN). Its build
checks the application shell, server rendering and interactions. Wrangler
bundles the result in a temporary directory. Keep the GitHub preview
until a separate trusted job can publish and revoke exactly the reviewed
artifact without exposing credentials to the build.

Studio also watches its notifications and code generation dependencies.
The dry run bundles the Worker locally. None of these tasks requests a cloud
login, creates a preview or publishes a site. Only the website runs in an
environment: `site-build` (root `tartan.cue`), which has no secrets and adds
the two hosts its build needs: the API gateway it prerenders from and the
content CDN its cover images, pre-rendered D2 SVGs, and English VTT captions
(`watch/[...slug].astro`) come from. Its fonts come from installed
packages. It has its own `website` pipeline, so the other sites keep the
default hosts.

Rawkode.dev checks that the preview D1, KV and R2 references differ from
production. It replays the installed Alteran SQL against a fresh local D1
and builds in a temporary directory. Sharp uses the pinned Node runtime's
C++ library on Linux and an existing Red Hat Text font for SVG text.
The check compares the generated social image with its client copy and
bundles the generated Worker using Wrangler's dry run. It has no authority
to create, update, migrate or delete a preview. Keep both GitHub preview
workflows until an approved publisher and close event can identify the
same preview and prove isolation, failure handling and cleanup.

Rawkode News is not in this pipeline yet. Its build needs the Sora, IBM Plex
Sans and Monaspace Neon fonts from Astro's font providers, and Tartan's
sandbox has no network, so Astro builds without them and exits cleanly.
Add it when the fonts are available offline, with a check that each weight
references a local WOFF2 file.

Run these commands from a clean checkout at the repository root.

```sh
cuenv sync -A
bash tools/academy-service-checks/sites/workspace.test.sh
bun test tools/academy-service-checks/
cuenv ci --pipeline sites --path tools/academy-service-checks --all
cuenv ci --pipeline website --path tools/academy-service-checks --all
```

Keep the GitHub pull checks and the design system's main and manual
workflow until each has matching evidence. Check the exact revision,
attempt, selected tasks, failures and recovery on Namespace. Exercise
affected branches, an approved external pull without credentials, an
unrelated edit and the main and manual paths. Verify the Studio test
counts and local bundle. To roll back, revert the sites pipeline and its
tests. The service check and site deployments are independent.
