# Tartan delivery recovery drill

Use this drill to recover a reviewed source tree and check local delivery
inputs when the forge is unreachable. It has no registry write, cluster,
credential or publishing operation. A source snapshot contains neither
Git history nor a backup of repository data, the forge database or Rivet.

## Keep a recovery record outside Tartan

For each release retain an independently approved record with the canonical
main commit, the source pack SHA-256, the four approved image
digests and the last healthy Flux artifact digest. Record which source
commit produced each image. The pilot may have been built at an earlier
commit. Resolve digests from trusted build records and confirm the review
and the exact source revision independently. A checksum stored only beside
a file does not establish its origin.

Keep a separate tested copy of this tool, Bun, Git, CUE, the source pack,
image indexes and OCI layouts in operator-controlled storage independent
of the forge, its cluster and the publishing registry. Protect the pack
like the source repository. It contains the committed tree only. Never
include .git, state, secrets, environment dumps, login files, runner
workspaces, caches or untracked files. Follow the project's source review
and secret scanning requirements before transferring a snapshot. Keep an
access-tested, independently retained copy of the required extension
modules, signed release artifacts, deployment manifests and the previous
good set. Store credentials separately through the existing operator path.

## Prepare and verify while the primary systems are available

Use a clean clone of the canonical repository. Run `cuenv sync -A` at
the repository root and inspect any generated changes separately. Supply
an empty private directory as `KIT`. Use reviewed image digests with
the `sha256:` prefix. Record the engine and collector separately from
the new gateway. The three containers in `engine.yaml` use the engine
release already selected by its operator.

```sh
umask 077
tool=tools/tartan-recovery/kit.ts
cp "$tool" "$KIT/kit.ts"
bun test tools/tartan-recovery/
cuenv ci --path tools/tartan-recovery --pipeline rehearsal --all
bun "$tool" capture "$REV" "$KIT/source.pack"

registry=ghcr.io/rawkode-academy/tartan
collector=docker.io/otel/opentelemetry-collector-contrib
crane manifest "$registry@$FORGE" > "$KIT/forge.json"
crane pull --format=oci "$registry@$FORGE" "$KIT/forge"
crane manifest "$registry/ci-pilot@$PILOT" > "$KIT/pilot.json"
crane pull --platform linux/amd64 --format=oci "$registry/ci-pilot@$PILOT" "$KIT/pilot"
crane manifest "$registry@$ENGINE" > "$KIT/engine.json"
crane pull --format=oci "$registry@$ENGINE" "$KIT/engine"
crane manifest "$collector@$COLLECTOR" > "$KIT/collector.json"
crane pull --format=oci "$collector@$COLLECTOR" "$KIT/collector"
```

The capture prints the digest to record. Save the index bytes unchanged.
Keep the index even when pulling only the pilot's AMD64 manifest. The
capture excludes other commits and refuses submodules. Pack processing
is bounded to 512 MiB. Use new destinations for a retry.

Keep an independently approved SHA-256 of `$KIT/images.json` with the
release record. Replace every placeholder in this example. Verify each
source revision and platform against the release provenance. The engine
revision and collector version must match the actual tags in the reviewed
GitOps source. Do not substitute a new engine during a gateway recovery.

```json
{
  "format": 1,
  "revision": "<40-character main commit>",
  "repository": "recovery.example.test/platform/tartan",
  "forge": "sha256:<gateway index>",
  "pilot": "sha256:<runner index or manifest>",
  "engine": {
    "revision": "<40-character engine commit>",
    "digest": "sha256:<engine index>"
  },
  "collector": {
    "version": "<major.minor.patch>",
    "digest": "sha256:<collector index>"
  }
}
```

For a native single-manifest pilot, save the exact registry manifest
instead of an index. Add `pilotRevision` to this record. Both the manifest
annotation and configuration label must match that independently approved
commit. It may differ from the gateway revision.

## Rehearse with the forge disconnected

Use a separately retained tool, trusted record and local files. Set
`PACK` and `IMAGES` to the approved source pack and image record digests.
Use absolute paths for `KIT`, `WORK` and `tool`. The output directories
must be new. These commands need no network.

```sh
umask 077
tool="$KIT/kit.ts"
bun "$tool" restore "$REV" "$PACK" "$KIT/source.pack" "$WORK/checkout"
cd "$WORK/checkout"
git rev-parse HEAD
git remote
git status --porcelain
bun "$tool" stage "$REV" "$IMAGES" "$KIT/images.json" "$WORK/gitops"
CUE_REGISTRY=none cue -C / export - < "$WORK/gitops/forge.cue" > /dev/null
```

Restoration checks the pack, writes a fresh shallow repository and runs
strict Git object checks. Expect the exact commit, no remotes and a clean
tree. Before staging, the tool verifies all four local image layouts. It
checks the index, platform manifests, configurations and every compressed
layer against their digests and sizes. Gateway, engine and collector each
require Linux AMD64 and ARM64. The AMD64 pilot must start the attempt
bootstrap in standby mode.

Staging writes a local copy of the committed GitOps files. It pins the
gateway's three containers and telemetry revision, the engine's restore,
server and backup containers, the collector and the runner. The gateway
and engine share the approved repository. The pilot and collector use
its `/ci-pilot` and `/collector` children. No images are copied and no
egress, module registry, identity or cluster configuration is applied.
Never deploy output from a failed command.

Confirm the independent registry serves every digest before rollout.
Review the rendered manifests in an isolated cluster. Even changing a
registry path for the same engine bytes can restart the StatefulSet.
Require a separate engine decision, a verified backup and a rollback
rehearsal. A fresh Namespace VM must prove both registry and blob egress.
Repeat the procedure separately for the last approved rollback set.

## Offline CUE modules

Keep [the module inventory and its evidence](modules.md) with the recovery
record. A source commit, a cached package and a list of tags alone cannot
reconstruct a reviewed module. Recheck the approved manifest and every
referenced blob for each live, rollback and backup pin while disconnected.
Then [restore the modules into an empty registry](modules.md#restore-into-an-empty-registry)
and test their imports with the source offline. Run the private restore on
a recovery host. The manual CI task uses synthetic inputs only.

## Bootstrap without the forge

Follow [the isolated bootstrap drill](bootstrap.md) to test the actual
Linux attempt binary with a restored source pack, pinned cuenv, the
verified public schema and a prepared Nix store. This needs no Tartan
server or runner identity. It cannot verify a new Namespace VM or a
result callback.

## Verify the three `tt` downloads offline

Keep all six files from one promotion in an immutable release directory.
Record the approved source SHA, builder and run for each platform, a
successful native `tt --version` on each, and an independently authenticated
digest of the concatenated checksum files. Preserve the previous release
as well. To produce a candidate record on a trusted Linux builder, use

```sh
cat tt-linux-aarch64.tar.gz.sha256 tt-linux-x86_64.tar.gz.sha256 \
    tt-macos-aarch64.tar.gz.sha256 | sha256sum
```

During recovery, obtain `TT_RECORD` (`sha256:<hex>`) from the approved
off-forge record. Never derive that input from the downloads being
verified. Use Bun, GNU tar and gzip in the isolated recovery environment.

```sh
bun tools/tartan-recovery/tt.ts "$KIT/tt" "$TT_RECORD"
```

The verifier checks exact checksum filenames, order, archive digests,
one executable regular member called `tt` per archive and ELF or Mach-O
architecture headers. It prints executable digests without running or
installing the programs. This cannot authenticate the builder or prove
that the binaries run on the target machines.

On 26 December 2026 the six public files gave a candidate digest of
`sha256:5e453f3af645efba72dfea21689dbf2f89d1417c9235e0a7b92140f6daf77955`.
All three passed the disconnected format and integrity drill. Only the
Linux x86-64 download was run offline and printed `tt 0.1.0`.
The rolling GitHub release still targeted
`d7c3c4dd8cf18e0f0941432dada231d691ec357f` from 24 December, with
assets replaced on 25 December. [Run 51800636895](https://github.com/rawkode-academy/rawkode-academy/actions/runs/51800636895)
built and published all three at
`e0c984217391fba10120f089ed44d920b4ce5ef9`. Matching timestamps and
adjacent checksums do not bind the downloaded bytes to that commit.
Treat this observation only as drill evidence. An approved provenance
record and independent release destination are still required.

## Recover the Linux rehearsal from native storage

The branch rehearsal in #276 promotes two single-platform OCI images
on a successful current attempt. Capture both by their independently
reviewed digests. Store them off the forge with the record and verifier.
These are rehearsal outputs only. They do not replace the production
indexes, the three-platform CLI record or the independently stored pilot.

```sh
registry=code.rawkode.dev/rawkode-academy/monorepo/tartan-release
crane pull --format=oci "$registry/forge@$LINUX_FORGE" "$KIT/native-forge"
crane pull --format=oci "$registry/tt@$LINUX_TT" "$KIT/native-tt"
```

With network access disabled and the two layouts mounted read-only, run

```sh
bun tools/tartan-recovery/native.ts "$REV" \
  "$LINUX_FORGE" "$KIT/native-forge" "$LINUX_TT" "$KIT/native-tt"
```

This checks both manifest annotations against the same commit, the
configuration and all layer sizes and hashes, the forge's runtime user
and entry point, the build marker, checksum, archive membership and
Linux x86-64 header. It never extracts or executes a downloaded binary.
Reject any mismatch. Keep the last good release while investigating.

On 26 December 2026 Tartan run `run_01maqxhdhfjaebmfsw2ec9w2ns`,
attempt `att_01maqxhdhhgywb94nrxe8fvk16`, executed modules, image,
tt and GitOps at `c959d31e770d72fc62b7fd1843afc748cf84c09b`.
The anonymously readable SHA tags and manifest bytes matched the run.

| Output | Digest |
| --- | --- |
| Linux forge, ten layers | `sha256:3648f1cc1f4f9d79d18c9b3447aca0540c2135311c7b7fac0645ca205582cca9` |
| Linux tt, two layers | `sha256:ff430c232cde746696bbc33fb5f3d7ad0a2cb33aba8ed9eed75493e4c6feddd8` |
| tt executable | `sha256:66276102b67fee0a42ce5e8685cea53411ef5269853d0495fa916763eb2830b9` |

Separate inspection found all nine provider type directories and the
exact lock from `7cf10931db1ba6b5e33189602e01d7afda7f7ca5`.
The downloaded CLI printed `tt 0.1.0` in a disposable Linux environment
with sockets denied. The rehearsal restored its own Flux bundle from
quarantine and used the existing pilot index `f889d143…`. Its GitOps
tag had no public manifest. No cluster reconciliation occurred.

## What still gates a release

1. Rehearse the complete module set with the registry check and recovery
   tooling in Tartan PR #226. Verify original bytes and provenance of every
   historical version on an isolated registry. Do not replace a published
   version or discard a pin to get a green check. Verify external cuenv
   versions too. The staged configuration still names the original registry.
2. Build both forge architectures natively from the reviewed revision.
   Validate the new pilot in an isolated registry. From a new Namespace VM
   with no previous layers, prove egress to the registry and blob redirects,
   the actual digest pulled, bootstrap and cuenv versions, report and event
   acceptance and one real successful task at the intended commit. Retain
   the run and attempt identifiers. A running cached pilot proves none of
   those properties about a replacement image.
3. Preserve Linux AMD64, Linux ARM64 and macOS ARM64 `tt` builds, checksums
   and distribution, manual dispatch and the Rivet engine rollout control.
   Use a publisher identity restricted to approved main releases. A PR
   job must never have it. The attempt registry quarantine is not a public
   release channel.
4. In an isolated cluster, use the pre-authorized operator path to exercise
   OCI restoration, module loading, Flux reconciliation, independent backup
   restoration and rollback to the last good digest. Verify the gateway,
   repository reads and writes, a new CI attempt and restored state. Follow
   the service's engine recovery procedure separately. A forge outage cannot
   rely on starting another job on that forge. Require explicit approval
   before any production recovery, promotion or switch of release channels.
5. Keep `.github/workflows/tartan-container.yml` until that rehearsal,
   required reviews, a real rollout and recovery evidence are recorded.
   The drill and a successful artifact push alone cannot authorize deletion.
