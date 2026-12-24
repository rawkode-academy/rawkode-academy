## 1. Forge and runner

- [x] 1.1 Read the inputs of `when.manual` from the default branch, and name what isn't supported
- [x] 1.2 Check the values when a run is created, and store them with the run
- [x] 1.3 Carry the declarations and values through the `builds` import and the SDK
- [x] 1.4 Give the runner the values, or the defaults for a push and a schedule, as `TARTAN_INPUT_<NAME>`; the same values for a rerun
- [x] 1.5 A push leaves a person's queued run alone

## 2. Cuenv Build and Environments

- [x] 2.1 The Run form, `start` with `inputs`, and the inputs on the run's page and in `pipelines` and `get`
- [x] 2.2 The inputs beside Approve and Reject in Environments
- [x] 2.3 `scheduleIssues`, `schedule.failed` and `schedule.passed`

## 3. Issues

- [x] 3.1 Open, comment on and close the issue from those events, once per event
- [x] 3.2 An author that isn't a person, on the page, in the list and in the tools

## 4. Before the first job moves

- [x] 4.1 Check that a pipeline can name an environment that only `tartan.cue` knows, because the Play release must not get cuenv's `production` environment
- [ ] 4.2 Check whether a build machine can run Android emulators

## 5. Docs and checks

- [x] 5.1 Update the docs: Native CI, Cuenv Build, Issues and Environments
- [x] 5.2 End-to-end test: a start with inputs, each refusal, a push while it waits, a rerun, a schedule that fails twice and passes
- [ ] 5.3 Publish the extensions' new versions
- [x] 5.4 Run `scripts/e2e.sh`
