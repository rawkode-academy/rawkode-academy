## ADDED Requirements

### Requirement: Manual starts take declared inputs
A pipeline whose `when.manual` on the default branch declares inputs SHALL accept a value for each when a person starts it. An input SHALL have the type `string`, `boolean` or `choice`, `string` when none is given, and MAY have a description, a default, options and `required`. The **Run** form SHALL show every input with its description and default, and the `start` tool SHALL accept the same values.

#### Scenario: Release to a chosen track
- **WHEN** a person with `builds.run` starts `playRelease` with `track` set to `beta`
- **THEN** one run of the default branch's commit starts, and its page shows `track: beta` and who started it

#### Scenario: Declared on a branch only
- **WHEN** a branch adds an input that the default branch doesn't have
- **THEN** a start that names it is refused

#### Scenario: Unsupported type
- **WHEN** a pipeline declares an input of the type `environment`
- **THEN** the Pipelines page says that the type isn't supported, and the pipeline can't be started by hand

### Requirement: The forge checks inputs
Before it creates a run, the forge SHALL refuse an undeclared input, a missing value for a required input without a default, a `choice` that is not among the options, a `boolean` other than `true` and `false`, and a value that has control characters or is longer than 1,024 characters. It SHALL also refuse two inputs that would set the same variable. The refusal SHALL name the input.

#### Scenario: Not an option
- **WHEN** `start` is called with `track` set to `internal; rm -rf /`
- **THEN** it is refused with the name `track`, and no run is created

#### Scenario: Required and missing
- **WHEN** a person starts a pipeline without its required input
- **THEN** it is refused with the input's name, and no run is created

### Requirement: Tasks read inputs as variables
`cuenv ci` SHALL get each input that has a value as `TARTAN_INPUT_<NAME>`, with the name in capitals and `-` as `_`. A run that a push or a schedule started SHALL get the defaults of the default branch. The forge and the runner SHALL not place a value in a command line or a script.

#### Scenario: Started by a push
- **WHEN** a push to main starts `playRelease`, whose input `track` has the default `internal`
- **THEN** `TARTAN_INPUT_TRACK` is `internal`

#### Scenario: No value
- **WHEN** an optional input has no default and no value was given
- **THEN** its variable is not set

### Requirement: Inputs stay with the run
The forge SHALL store a run's inputs with the run. A rerun SHALL use the same values. Whoever may see the run SHALL see them, and so SHALL the person who is asked to approve it.

#### Scenario: Rerun
- **WHEN** a run started with `track` set to `beta` is run again
- **THEN** the new attempt gets `TARTAN_INPUT_TRACK` as `beta`

#### Scenario: Approval
- **WHEN** the pipeline's environment needs an approval
- **THEN** the Environments tab shows the inputs beside **Approve** and **Reject**

### Requirement: A push does not replace a manual run
A push SHALL not replace or cancel a queued run that a person started. Two starts by people SHALL give two runs.

#### Scenario: Push while a release waits
- **WHEN** a person's run of `playRelease` is queued and a push to main starts the same pipeline
- **THEN** both runs take place, one after the other if the pipeline names an environment

#### Scenario: Two releases
- **WHEN** two people start the same pipeline with different inputs
- **THEN** each gets a run with their own values
