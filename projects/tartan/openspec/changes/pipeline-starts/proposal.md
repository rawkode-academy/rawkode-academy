## Why

Tartan already starts pipelines on a schedule and by hand, and such a run can already sign in to Infisical for its secrets. Three things keep the remaining GitHub jobs from moving:

- A manual start can't take inputs. The Google Play releases need a track, a status and a mode.
- A push to main silently replaces a manual run that is still queued.
- Nobody hears of a scheduled run that failed. On GitHub, three monitors open and close an issue themselves.

Nothing is built. Approving this also approves the suggested answers to the five [open decisions](design.md), unless the review says otherwise.

## What already works

| Need | Today |
| --- | --- |
| Schedules | `when: scheduled`, five-field cron in UTC. A time that passed while the forge was down starts the pipeline once |
| Manual starts | A **Run** button and the `start` tool, for people with `builds.run` |
| Trust | Both run the default branch's own commit and are trusted like a push to it |
| Secrets | The run gets a signed identity, and Infisical gives secrets to the environment it names. Tartan stores none |
| Protection | An environment limits branches and hosts, runs one deploy of a pipeline at a time, and can ask for an approval |

## What Changes

- **Inputs.** A pipeline's `when: manual` may declare inputs, in the form cuenv already has for GitHub. The Run button asks for them, the `start` tool takes them, and the tasks read them as variables.
- **A manual run isn't replaced.** A later push no longer replaces a queued run that a person started.
- **An issue for a failing schedule.** Where `tartan.cue` asks for it, a scheduled pipeline that fails opens one issue in Issues, and the next run that passes closes it.

## Capabilities

### New Capabilities
- `pipeline-starts`: inputs of manual starts, and what happens to a queued one.
- `scheduled-run-issues`: what Cuenv Build reports about scheduled runs, and when.

### Modified Capabilities
- `issues-extension`: opens and closes issues that Cuenv Build reports.

## Not part of this

- Secrets stored in Tartan. They stay in Infisical.
- macOS, ARM and Windows jobs, and Tartan's own release. They stay on GitHub.
- Moving any job. Each moves in its own pull request once this is live.

## Impact

- Forge: reads the inputs from the default branch, checks them, stores them with the run and gives them to the runner. The `builds` import carries them.
- Runner: passes them to `cuenv ci`.
- Cuenv Build: the form, the tool, the run page and the events. A new minor version.
- Issues: listens to those events. A new minor version.
- cuenv: no change for inputs. Secrets need the release that contains `identityId`, which is on its main and not released yet.
- Docs: Native CI, Cuenv Build, Issues and Environments.
