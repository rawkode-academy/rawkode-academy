## 1. Build

- [ ] 1.1 Add the project: `flake.nix` and `flake.lock`, the workspace with two requests, and `env.cue` with the `check` task.
- [ ] 1.2 Run `cuenv sync -A` and commit the `cuenv.lock` entry.

## 2. Prove

- [ ] 2.1 Run `cuenv task check` against the real gateway from a machine that can reach it, then set the floors from the counts.
- [ ] 2.2 Raise a floor on purpose and confirm exit 1.

## 3. Later

- [ ] 3.1 Add a Tartan pipeline and a minimal environment allowing `api.rawkode.academy`, in a separate pull request that lands on main first.
