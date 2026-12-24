## ADDED Requirements

### Requirement: Failing schedules are reported when asked for
With the setting `scheduleIssues`, Cuenv Build SHALL emit `x.cuenv-build.tartan.rawkode.academy.schedule.failed` when a run that a schedule started ends in any way but passing, or can't be started, and `x.cuenv-build.tartan.rawkode.academy.schedule.passed` when a run of that pipeline on the default branch passes after such a failure. The events SHALL carry the project, the pipeline, the time, the outcome and the run's id, and no output of the run. Without the setting it SHALL emit neither.

#### Scenario: Off by default
- **WHEN** a scheduled run fails and `tartan.cue` doesn't set `scheduleIssues`
- **THEN** no event is recorded

#### Scenario: Machine lost
- **WHEN** a scheduled run ends as `infra_error` or `timed_out`
- **THEN** `schedule.failed` is recorded with that outcome

#### Scenario: Fixed by hand
- **WHEN** a schedule has failed and a person's run of the same pipeline then passes
- **THEN** `schedule.passed` is recorded

#### Scenario: Failed push
- **WHEN** a run that a push started fails
- **THEN** no event is recorded
