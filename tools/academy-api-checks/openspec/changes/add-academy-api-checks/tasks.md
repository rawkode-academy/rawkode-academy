## 1. Build

- [ ] 1.1 Add `flakes/kurlo` and the project's `flake.nix` and `flake.lock`.
- [ ] 1.2 Add the workspace with five requests and `env.cue` with the `check` task.
- [ ] 1.3 Run `cuenv sync -A` and commit what it generates.

## 2. Prove

- [ ] 2.1 Run `cuenv task check` against the real gateway from a machine that can reach it, and set the minimum counts from the result.
- [ ] 2.2 Break one check on purpose and confirm exit 1.

## 3. Later

- [ ] 3.1 Add a Tartan pipeline and an environment that allows `api.rawkode.academy`, in a separate pull request that lands on main first.
