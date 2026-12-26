# Rehearse a candidate CI runner

The manual `tartan/pilot` pipeline builds the Linux amd64 image that
bootstraps a Namespace attempt. It does not change the active runner, the
forge image, the module registry, GitOps or a `latest` tag. Keep the mirror
job in place. The draft runner pin in #188 and offline rehearsal in #240
cover other parts of this handover.

Run these checks from a clean checkout at the reviewed revision. Inspect
any baseline drift from root sync separately. The image task deliberately
refuses a dirty checkout.

```sh
cuenv sync -A
cuenv ci --path projects/tartan --pipeline pilotcheck --all
cuenv ci --path projects/tartan --pipeline pilot --all --dry-run
```

`pilotcheck` captures the request with a local stand-in for BuildKit and
tests the input archive, revision, destination, failure and cleanup.
It makes no push. The image task always builds the original Dockerfile from
the exact committed inputs. The dedicated default-branch environment adds
only the Terraform registry and HashiCorp release hosts needed by the
locked providers. The runner already allows Docker Hub, Debian on HTTPS,
Nix, GitHub release assets, crates.io, npm and the forge. Check real blob
redirects and dependency hosts before signing off. The job uses the
short-lived Tartan attempt grant. Never supply a GitHub token, copy a
Docker login into the context or print launch specifications.

The provider lock comes from the Academy monorepo, at the commit that
`_monorepoCommit` in `env.cue` names, and not from the checkout. The image
can then be built from a repository that holds only Tartan. Move the commit
when the monorepo's `cuenv.lock` gets another provider or version. The mirror
job gives no such commit and takes the files of its own checkout.

## Restricted generated-file checks

The baked CUE types let cuenv discover projects. A full `cuenv sync -A`
also revalidates all the provider binaries against the archives pinned by
`cuenv.lock`. The image build populates a dedicated provider directory and
checks it again with networking disabled. The last stage copies just that
directory and the generated types, never a user cache. The directory is
owned by root and read-only. No project gets a new network grant.

Only the repository check sets `TF_PLUGIN_CACHE_DIR` to
`/opt/tartan-cache/providers`. On a fresh runner, verify the check as the
attempt user without registry egress. Compare its generated files with the
same checkout on a machine with the locked dependencies. A new provider
pin needs a matching candidate built and reviewed before that check can
pass. Never skip a pin, inject a provider binary into a PR or allow the
pull job to update a shared cache.

## Before changing any live runner

1. In an approved isolated installation, check the applied configuration
   and default SHA. Use **Builds → Pipelines** to run `pilotcheck`, then
   `pilot` on a fresh Namespace VM. Record the exact ref, head, attempt,
   task outcome and immutable digest. The quarantine grant only covers
   `code.rawkode.dev/rawkode-academy/monorepo/ci/att_…` in this deployment.
   A different rehearsal forge must explicitly review its own destination.
2. Inspect the promoted `tartan/ci-pilot:<head>` manifest under the
   repository. Verify its digest, revision annotation and image label
   against the exact successful head. Demonstrate that a failed, stale or
   superseded attempt cannot promote an image. Keep the old good digest.
3. Retain the approved source pack, image bytes, modules and GitOps inputs
   outside the forge. Verify the offline runner using the independent
   revision and digest per #240. Prove access to the separate recovery
   registry while the forge and the normal artifact source are unavailable.
4. Pin only the isolated forge to the new digest. From a new VM without a
   cached image, record the resolved registry and blob hosts, pull digest,
   bootstrap, cuenv version and executed task with its run and attempt IDs.
   Check event and final report delivery. An older runner successfully
   building this candidate proves only that the older runner worked.
5. Demonstrate rollback on the isolated forge by restoring the previous
   known-good digest from the external copy and running an actual task.
   Obtain approval before a live pin change. Keep the mirror until the
   main/manual/PR trigger paths, both forge architectures, pinned modules,
   release binaries and independent GitOps recovery are all verified.

Merging changes under `projects/tartan` can still start the mirror's
production release. Review that effect before merging.
