## 1. Grant and quarantine

- [x] 1.1 `ci::registry`: grant derivation, parsing, quarantine names, promoted names
- [x] 1.2 `CiLedger::CheckRegistryGrant`: live attempt, inside deadline, constant-time secret check
- [x] 1.3 Registry: grants push only to their quarantine and read other public images anonymously; other credentials can't push to `ci/`

## 2. Promotion

- [x] 2.1 `Repo` actions `ListOciTagged` and `PromoteOciImage` with events carrying `promoted_from`
- [x] 2.2 Ledger promotes after a pass whose check moved, only images whose revision annotation is the head commit
- [x] 2.3 `ci_ledger` integration test: grant login, quarantine push, refusals, no promotion while running, promotion on pass, the wrong revision not promoted, the grant ends with the attempt

## 3. Runner

- [x] 3.1 Bootstrap `RegistryLogin` (redacted `Debug`), Docker config, environment for `cuenv ci`
- [x] 3.2 Namespace backend derives the login from the clone URL and lease token
- [x] 3.3 Rootless BuildKit (v0.35.2, digest-pinned) in the pilot runner image
- [x] 3.4a cuenv `tartan` provider; GitHub sync honours per-pipeline `providers` (cuenv/cuenv#855)
- [x] 3.4b Discovery records each project's `tartan` pipelines; a push runs `default` and those
- [ ] 3.4c `image` task and pipeline in `projects/tartan/env.cue` (needs the cuenv release with `tartan`)
- [ ] 3.5 Live run on Namespace: the Tartan image is built, promoted, and pulled back by the registry test
