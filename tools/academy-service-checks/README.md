# Academy service checks

One Tartan job runs the test and Worker bundle checks of the 35 projects
using `#PlatformService`. It shares one code generation step and one frozen
Bun install. Every service gets its own task. A skipped suite (no tests
directory) still runs the bundle checks. A failure in one service should
leave independent services free to finish.

cuenv 0.94 can revisit a non-hermetic dependency for each selected task.
The setup records the exact installed revision in the checkout only after
both commands succeed. It checks each local cf binary before reusing that
install. CI starts from a fresh checkout. Tasks explicitly enter the
repository or service directory so they also work when launched from this
project. Bundles use only the installed CLI. No executable is fetched on
demand.

The job has no environment, cloud credentials or deployment step. Its inputs
include the service directory, inherited CUE, shared packages, Bun and Nix
inputs and the original check workflow during migration. A change to one
service's code selects just that service. A lockfile change or an inherited
`env.cue` change can run all 35. Names starting with `game-` distinguish the
games from platform services of the same name.

Run from a clean committed checkout. Sync the repository first, then run
the selection tests. Each scenario uses a temporary Git commit and an
explicit Tartan context. The second command runs the full check.

```sh
cuenv sync -A
bun test tools/academy-service-checks/
cuenv ci --pipeline check --path tools/academy-service-checks --all
```

When adding a service, import its project and add its name to the pipeline
and service map. The full-selection test compares the map against the
actual service definitions.

## Cutover

Keep all existing generated checks while validating this pipeline on the
applied branch. Record the exact attempt, revision, task list, test and
bundle results on Namespace. Include a service-only edit, shared input,
unrelated change, manual run and an approved external pull request. Verify
that failure is visible on the same revision, credentials are absent and
the complete run fits the runner's CPU, disk, memory and time limits.
A no-work result cannot prove execution. The games and platform deploy
proposals in #235 and #236 are separate from these checks.
