## Open decisions

The first three differ from what you asked for earlier. This text follows your second review.

| Question | Suggested | Why |
| --- | --- | --- |
| 1. Leave out new hooks for commits? | Yes | The event for a push exists, and an extension can already read the push's commits. The only new hook is the question before a run. |
| 2. Take the paths from a tested commit on main, instead of generating them on every push? | Yes | cuenv already works them out on the build machine. Generating them on push needs cuenv's evaluator inside an extension and a right to read the repository's files. Cuenv Build still owns and caches them. |
| 3. Leave out paths for each commit of an open pull request? | Yes, at first | A pull request that changes Tartan's code then starts a machine on every push, also for a later README change. The numbers will show whether more is worth it. |
| 4. Should a change to what a required test runs need your approval on its page? | Yes, once skipping is on | A pull request can still weaken the test itself. The test gets a file of its own, because `env.cue` changed in 9 of the last 200 commits. |
| 5. When may skipping be turned on? | After two weeks of watching, at least 100 proposed skips and no wrong one | You approve the switch in its own pull request, with the numbers in it. |

## Decisions

### D1 The tested commit
A commit counts as tested when a machine passed the pipeline for a push to the default branch and compared it with nothing or with a tested commit. A skipped run never makes a commit tested. The newest such commit is the baseline. The forge picks it once, stores it on the run and gives the same one to the question and to the machine.

At the start no commit counts, so the first run on main tests everything.

Example: A passes, B breaks the Rust code and fails, and a pull request from B changes only docs. Today the machine compares with B and the check passes. From now on it compares with A, runs the Rust tests and fails.

Pipelines that name an environment keep today's comparison.

### D2 The manifest
When a machine tests a commit on the default branch, cuenv reports the manifest with the events it already streams. It holds the inputs of the pipeline's tasks and of the tasks they need, also in other projects; every CUE file that was read and the directories it looked in; `cue.mod`, `cuenv.lock` and the Nix files. It also names the format, the project, cuenv's version, the build image's digest and the build policy.

Manifests from other branches are ignored, so a pull request can't change the list it is judged by.

### D3 When there is nothing to do
All of these must hold, or a machine starts:

- The baseline has a manifest and is at most seven days old.
- cuenv's version, the image's digest and the build policy are the ones a new run would get.
- No changed file is an input, or a file that the manifest names.
- No `.cue` file was added, changed or removed in a directory that the manifest names, nor anything in `cue.mod`.

The two commits are compared directly. Both names of a renamed file count, and so does a changed file mode. A link or submodule counts as the file it is, and nothing follows it. Above 10,000 files the comparison is cut off, and a machine starts.

The tag `latest` can't be compared, so the forge has to name the build image by its digest first.

### D4 The question
The gate is `ci.select`. The forge asks once per push, about all its runs together, before they join the queue and outside the loop that starts machines. So a full queue can't hold up an answer, and a slow extension can't hold up the queue. All answers have 10 seconds together.

For each run an extension answers "nothing to do", "needs a machine" or not at all. A run is skipped only if at least one says "nothing to do", none says "needs a machine" and none failed.

It isn't asked about manual starts, schedules, **Run again**, tags, forks, or a pipeline that names an environment. An answer counts only for the attempt it was asked about. If a newer push or **Run again** has replaced that one, the answer is dropped.

### D5 What a skipped check shows
It is `passed_no_work`, which exists and which required checks accept today. It says "Nothing to run: nothing it reads changed since <commit>", with links to that commit's run and the manifest. Cuenv Build shows a push's skipped runs as one line.

### D6 Watching, skipping, off
The switch is a setting of Cuenv Build in `tartan.cue`, read from the default branch, for each pipeline.

- **Watch:** Cuenv Build records its answer, and the machine starts. cuenv then selects tasks for the same commit and the same baseline. A page shows wrong skips, missed skips, time to answer, missing manifests, machine minutes and waiting time.
- **Skip:** one in ten skips still starts a machine, to keep checking. One wrong skip stops skipping for that pipeline until the setting changes.
- **Off:** removes the pipeline's manifests.

### D7 What this doesn't promise
- **It doesn't protect a test from being weakened.** A machine runs the test as the pull request defines it, as today. Decision 4 is the answer to that.
- **It trusts the declared inputs,** and so does cuenv. Watching can't find a missing one. `test` has at least one gap: it searches all of `projects/tartan` for a forbidden name, but declares only some folders. Before the switch, each task runs once in a copy that holds only its declared files.

### D8 Deployments, later
A is live, B is being deployed, and C takes B back. Compared with A, C changes nothing. If it's skipped, B still finishes and stays live. Skipping deployments needs the state that is really live, asked one at a time per environment. That is a specification of its own.
