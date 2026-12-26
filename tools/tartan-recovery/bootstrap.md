# Disconnected bootstrap rehearsal

A source pack and the OCI images alone do not cover every fetch. Before
a rehearsal, retain the Nix store closure used by the root flake, the
pinned provider schemas in the pilot and the public CUE dependency of
the repository. Rehearse without the source forge, publishing registry
or Internet access. Use a disposable, isolated Linux AMD64 environment.
Do not run this procedure against a production runner.

## Required inputs

- Use an independently reviewed revision containing this project. Verify
  the source pack, restore it with [the recovery kit](README.md) and
  check the tree. Make the restored Git object database available as a
  local bare repository readable by UID 1000. Include no remote URL,
  Git helper, user configuration, deployment key or untracked files.
- Verify the pilot manifest, configuration and every layer. Check the
  extracted bootstrap and cuenv binaries against the approved release.
  The launcher checks the pinned Linux x64 cuenv 0.94.0 release digest.
  Keep the Nix store in the disposable copy writable by the runner and
  verify that the root flake can resolve with networking off. The pilot
  bakes Tartan's own flake, which can differ from the root flake.
- Install a trusted copy of `offline-cuenv.sh` outside the checkout. Use
  an absolute root-owned directory `$SEED` readable by the runner, with
  the launcher executable and just two public blobs beneath it. Keep the
  full recovery record, module inventory and other backups private.
- These blobs belong to `github.com/cuenv/cuenv@v0.92.0`, the repository
  schema. Confirm the [module provenance](modules.md) independently
  against OCI manifest
  `sha256:6cb97c480863cad1fc9e4dbf1ca9a6df4af83e78246c3c8ab1e8a7d871ce51fb`.
  Put them in `$SEED/blobs/sha256/` under the names below. Review and
  update both pins and the launcher when the toolchain changes.

| File | Name in the blob directory |
| --- | --- |
| Module ZIP | `5caf1d36bfafe7e3d6de2948e708f19c1a5714f766718dcae027b08aa3d4f43f` |
| Module file | `77706f46e39a8ece29c2891653131fa6643a964119f4b11aba89da0e4768cbe6` |

## Run and inspect

Block network access outside the process and verify the block first.
Use the pilot's root bootstrap in a fresh disposable machine, with a
new root-owned `$WORK` accessible by the runner. Never change a live
launch command or enable local clones in production. The local clone
option is reserved for this offline test. The example keeps the
result envelope private. Do not publish it or its log tail.

```sh
umask 077
env -i PATH=/nix/var/nix/profiles/default/bin:/usr/local/bin:/usr/bin:/bin \
  HOME=/root LANG=C.UTF-8 /usr/local/bin/tartan-attempt-bootstrap \
  --allow-local-clone-url --clone-url "$BARE" --head-sha "$REV" \
  --no-base-reason manual --event manual --ref-name refs/heads/rehearsal \
  --run-id local-offline --attempt-id local-recovery \
  --project-root tools/tartan-recovery --pipeline rehearsal \
  --work-dir "$WORK/src" --control-dir "$WORK/control" \
  --runtime-dir "$WORK/runtime" --cuenv-bin "$SEED/offline-cuenv.sh" \
  --prebaked-cue-gen /opt/tartan-cache/cue-gen \
  --npm-cache-dir /opt/tartan-cache/npm --timeout-secs 600 \
  >"$WORK/envelope.json"
```

Require exit code zero, `head_sha_verified`, no timeout or oversized
report and root ownership with mode 0444 for `control/context.json`.
The launcher checks UID and GID 1000 and the exact drill invocation,
seeds only a new private CUE cache and passes the report FD through
to the original cuenv binary. Decode `report_bytes_b64` locally. Require
the exact revision in `context.sha`, the manual Tartan event, project
`tartan-recovery`, pipeline `rehearsal`, selection `executed` and the
successful `drill` task. Repeat in a fresh directory with a missing or
changed blob. Expect a nonzero result and no passing report. Restore
the reviewed set and repeat the successful run.

## Local observations on 26 December 2026

The GitHub release for `99f3689ee592fc35d1fd913ce68774cd5bb5e82c`
reused the earlier pilot. Both indexes below select the same AMD64
manifest, including all 13 layers. A different index digest alone
cannot prove replacement of a runner.

| Item | SHA-256 |
| --- | --- |
| Earlier pilot index | `80855af96ff873122bbcff67696c1a2fbccca09616f5c86e194f1060f4d74020` |
| Reused pilot index | `f889d14363b14449342c383d9751bb8c4834accf7472350106fd93d457d863f7` |
| Linux AMD64 manifest | `8ee1301a2d0a024204cf67b5f78a3abd6fe5b64f40fa66e15e9a09c436682831` |
| Attempt bootstrap | `70f58dcdc2cc3bcaff9560054d1aeeb8a927a77a20062dba60a1083e3192a0e3` |

A disconnected local attempt on the #240 revision
`626ffbc155bea1f05a14e568534510c8768341f8` verified the Git head
then failed to resolve the schema from `registry.cue.works`. With
those two public blobs supplied to a new cache, the same bootstrap
and CLI reported all seven tests passing, with 66 assertions. The
socket filter blocked new network connections. The local Nix store
already held the runtime dependencies.

This procedure leaves the actual fresh VM pull, registry and blob
egress, event delivery, protected identity, production rollout and
rollback gates in place. It supplies no identity or result token,
contacts no cluster and cannot establish recovery of private data.

At revision `29d5959eeae3ee54c15a39dadbce0041b3dbbaaf` two separate
socket-denied attempts used the checked-in launcher, a new bare source
pack and new runtime and control directories. Both verified the exact
Git head. Omitting the module file caused exit 1 with no success report.
The complete pair succeeded in 65 seconds. The report named the approved
head, the manual Tartan event, `tartan-recovery/rehearsal`, selection
`executed` and one successful `drill` task. The context was root-owned
and read-only (0444) and the checkout owner was UID 1000.
