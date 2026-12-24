## ADDED Requirements

### Requirement: One tested baseline
A commit SHALL count as tested by a pipeline only when a machine passed the pipeline for a push to the default branch, compared with nothing or with a commit that counts as tested. A push's run in a pipeline without an environment SHALL be compared with the newest tested commit, or with nothing if there is none. The forge SHALL choose it once and use the same one for the question and the machine. A run that passed without a machine SHALL NOT make its commit tested.

#### Scenario: Broken default branch, then a docs-only pull request
- **WHEN** commit A was tested, commit B changes Rust code and fails, and a pull request that starts from B changes only docs
- **THEN** its run is compared with A and runs the Rust tests

#### Scenario: A README push after that
- **WHEN** the next push to that pull request changes only a README
- **THEN** the run is compared with A again, and the Rust tests run

#### Scenario: Two unrelated pushes
- **WHEN** two pushes to the default branch pass without a machine
- **THEN** a third is still compared with the last commit that a machine tested

### Requirement: The manifest comes from a tested commit
Cuenv Build SHALL keep, for each tested commit it may compare with, the manifest that cuenv reported from the machine. The manifest SHALL name the inputs of the pipeline's tasks and of all tasks they need, every CUE file read, the directories searched for CUE, `cue.mod`, `cuenv.lock`, the Nix files, the project, cuenv's version, the build image's digest and the build policy. Cuenv Build SHALL ignore a manifest from any other branch or from a fork.

#### Scenario: A pull request narrows its inputs
- **WHEN** a pull request takes `crates/**` out of the inputs of `test` and changes a file there
- **THEN** a machine starts, because the default branch's manifest still names it

### Requirement: Doubt starts a machine
Cuenv Build SHALL answer "nothing to do" only if all of this holds, and otherwise that a machine is needed:

- the manifest is there, and its commit was tested at most seven days ago;
- cuenv's version, the image's digest and the build policy are those a new run would get;
- the comparison is complete;
- no changed file is an input or named by the manifest;
- no `.cue` file changed in a directory it names, and nothing in `cue.mod`.

A task without declared inputs SHALL always need a machine.

#### Scenario: Another project changed
- **WHEN** a push changes only `projects/dern/android/App.kt`
- **THEN** the answer for Tartan's `test` is that there is nothing to do

#### Scenario: A new CUE file
- **WHEN** a push adds `projects/tartan/extra.cue`
- **THEN** a machine starts

#### Scenario: A new build image
- **WHEN** the forge's build image changed since the tested commit
- **THEN** a machine starts

#### Scenario: Too many changes
- **WHEN** more than 10,000 files differ
- **THEN** a machine starts

### Requirement: Commits are compared directly
The forge SHALL give an extension that may read Git the files that differ between two commits of its own repository, without looking for a common ancestor. Added, removed and changed files and changed file modes SHALL be listed, a renamed file under both names, and a link or submodule as itself. It SHALL list at most 10,000 files and say when there are more.

#### Scenario: Renamed
- **WHEN** a file moves from one folder to another
- **THEN** both paths are listed

### Requirement: The forge asks before the queue
Before the runs of a push join the queue, the forge SHALL ask each extension on the repository whose manifest lists the gate `ci.select`, once for all runs together. It SHALL name each run's project, pipeline, ref, commit and baseline, and the cuenv version, image digest and policy it would get. It SHALL wait at most 10 seconds for all answers together, outside the loop that starts machines.

#### Scenario: Full queue
- **WHEN** every slot is in use, an ordinary run waits, and a later push has nothing to do for `test`
- **THEN** that check passes without waiting for a slot

### Requirement: Some runs always get a machine
The forge SHALL NOT ask about manual starts, schedules, **Run again**, tags, commits from forks or pipelines that name an environment. It SHALL create no run for a fork's commit before somebody has approved that commit.

#### Scenario: A deployment
- **WHEN** a commit reverts one whose deployment is still running
- **THEN** no extension is asked about the deployment, and its run is queued as today

#### Scenario: A commit from a fork
- **WHEN** somebody opens a pull request from a fork
- **THEN** no run exists until the commit is approved, and then a machine starts

### Requirement: Only a clear answer skips a run
A run SHALL pass without a machine only if at least one extension answers "nothing to do", none answers that a machine is needed, and none fails or is late. An extension MAY give no answer for a run. The answer SHALL count only while the attempt it was asked about is still the newest for its check. In every other case the run SHALL join the queue.

#### Scenario: An extension fails or is slow
- **WHEN** an extension fails or doesn't answer in time
- **THEN** the push's runs join the queue

#### Scenario: Late answer
- **WHEN** an answer arrives after a newer push or **Run again** replaced the attempt
- **THEN** it changes nothing

### Requirement: A skipped check shows its evidence
A run that passes without a machine SHALL end as `passed_no_work` and keep the reason, the tested commit and its run, the manifest's digest, cuenv's version, the image's digest and the policy.

#### Scenario: Why did this pass?
- **WHEN** somebody opens such a run
- **THEN** the page names the tested commit, links its run and says that nothing the pipeline reads has changed since

### Requirement: Watching comes first
The configuration on the default branch SHALL say for each pipeline whether Cuenv Build watches, skips or does nothing, and nothing SHALL be the default. While it watches, every run SHALL get its machine, and Cuenv Build SHALL compare its answer with the tasks that cuenv selected for the same commit and baseline. It SHALL show wrong skips, missed skips, time to answer, missing manifests, machine minutes and waiting time.

#### Scenario: A wrong skip while watching
- **WHEN** Cuenv Build would have skipped a run for which cuenv selected a task
- **THEN** the page shows it as wrong, with both commits and the task

### Requirement: Skipping keeps proving itself
While it skips, Cuenv Build SHALL let one in ten runs with nothing to do start a machine and compare the result. After one wrong skip it SHALL ask for a machine for every run of that pipeline until its setting changes. Turning a pipeline off SHALL remove its manifests.

#### Scenario: A wrong skip while skipping
- **WHEN** a sampled run selects a task
- **THEN** no further run of that pipeline is skipped until the setting changes
