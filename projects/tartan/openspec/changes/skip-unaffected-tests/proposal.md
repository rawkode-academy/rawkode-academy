## Why

Every push starts a build machine for Tartan's `test`, also when the push has nothing to do with it. That costs about two minutes and one of six build slots to learn that nothing has to run.

A check that passes without running must be right. So this starts with one pipeline, only watches at first, and says on every such check why it passed.

Nothing is built.

## What Changes

- **One question for extensions.** Before a push's run joins the queue, the forge asks "does this have anything to do?". Core still creates every run. It learns nothing about paths or tasks.
- **Cuenv Build answers** from a manifest: what the pipeline reads, as cuenv itself reported it from a tested commit on the default branch. It compares that with the files that changed since that commit. If it isn't sure, a machine starts.
- **One tested commit for both.** The question and the machine compare with the same commit, and only a commit that was really tested counts. Today a branch is compared with the newest commit on main, even if its test failed.
- **First it only watches.** Every machine still starts, and Cuenv Build shows where its answer and cuenv's differ. Skipping is a later switch, for each pipeline.

Only Tartan's `test` takes part at first.

## What it may save

This is an estimate, not a promise. Over the last 200 commits on main (22 to 24 December), `test` would have started 108 to 121 machines instead of 200, depending on how the gap in its declared inputs is closed ([D7](design.md)). The estimate assumes that every test passed and that no manifest was missing. Pull requests weren't counted. The first two weeks measure the real number.

## Capabilities

### New Capabilities
- `unaffected-tests`: when a run may pass without a machine, and the evidence it needs.

## Not part of this

- **Deployments.** Skipping one could lose a rollback. So moving the 64 deploys to Tartan still costs a machine each on every push.
- **Pull requests' own passes, and commits from forks.** A pull request is compared with the default branch only. A fork's approved commit always gets a machine.
- **Evaluating CUE in an extension,** and letting extensions read a repository's files.
- **Closing issues from commits.** That is the specification `close-issues-from-commits`.

## Impact

- **A failing main shows on more pull requests.** One that contains the broken commit now runs the broken tests too, and fails until main is fixed. A pull request with the fix passes.
- Forge: the question, the tested commit, and a build image named by its digest. One restart.
- cuenv: the manifest. That needs a release.
- A new version of Cuenv Build. Docs: Extensions, Native CI and Cuenv Build.
- Replaces the proposal `checks-without-a-machine` (pull request 136).
