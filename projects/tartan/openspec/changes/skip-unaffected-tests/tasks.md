## 1. cuenv

- [ ] 1.1 Report the manifest of a pipeline with its events, and release cuenv

## 2. The forge

- [x] 2.1 The tested commit as the baseline of push runs without an environment
- [ ] 2.2 Name the build image by its digest, and record digest, cuenv version and policy on each run
- [x] 2.3 The gate `ci.select`: one question per push, before the queue, 10 seconds for all answers
- [x] 2.4 The direct comparison of two commits
- [x] 2.5 Tests: a failing, slow or missing extension; an answer after a newer push or **Run again**; a full queue; a restart while waiting

## 3. Cuenv Build

- [x] 3.1 Keep the manifests, answer, and show the evidence on the run
- [x] 3.2 The switch, and the page with the comparison
- [x] 3.3 Tests: a broken main, then a docs-only pull request, then a README push; a new CUE file; a changed imported module; a task of another project; a changed Nix lockfile; a new build image

## 4. Watching

- [x] 4.1 Declare what `test` reads, and run each task in a copy with only its declared files
- [ ] 4.2 Update the docs, release with one restart, and watch `test`
- [ ] 4.3 After two weeks, report the numbers

## 5. Skipping, after its own approval

- [ ] 5.1 Give the definition of `test` a file of its own, which needs an approval to change
- [ ] 5.2 Turn skipping on for `test`
