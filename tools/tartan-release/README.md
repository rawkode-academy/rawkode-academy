# Tartan's release, on Tartan

`.github/workflows/tartan-container.yml` still makes the live release. This builds the same things on Tartan and
publishes nothing that anybody uses: a rehearsal.

| Part | What it does | Where it goes in the rehearsal |
| --- | --- | --- |
| `modules` | Builds every first-party module and publishes it | A registry on the build machine, thrown away |
| `image` | Builds the forge's image, pulls it back and looks inside | `rawkode-academy/monorepo/tartan-release/forge` |
| `tt` | Builds `tt` for Linux on x86 as one static file, with a checksum | `rawkode-academy/monorepo/tartan-release/tt` |
| `gitops` | Packs the cluster's settings with the digests of the image and the runner, and reads them back | The run's own quarantine, thrown away |

A push to the branch `ci/tartan-release` runs it. On main, start `tartan-release` / `rehearsal` in Builds.

The forge's image holds types of the infrastructure providers in the Academy monorepo's `cuenv.lock`.
`_monorepoCommit` in `env.cue` names the commit they come from. Move it when that lock gets another provider or
version. The run fails if the runner image has other types than that lock.

## Before a switch

- **A registry outside Tartan.** The cluster can't fetch Tartan from Tartan while it is down. ghcr.io needs a stored
  token that may write packages.
- **The runner image** isn't built here yet.
- **Listed modules that exist nowhere.** Every version in `projects/tartan/gitops/forge.cue` has to be readable.
- **ARM and macOS** stop. The images and `tt` are for Linux on x86.
- **Where people get `tt`.** Its download is a GitHub release today.
