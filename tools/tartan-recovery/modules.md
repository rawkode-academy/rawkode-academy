# Recover the exact CUE modules

Keep the public deployment list intact. Before changing any version, reconcile
three sets of dependencies with an operator who can see the whole deployment.

- **Live** covers every applied repository and project installation, pending
  configurations, direct version entries and dependencies in `cue.mod/module.cue`.
  Include private repositories. Cross-check the head, applied revision and
  project map. A code-only push may reuse a previous map. Refused or partial
  configurations need separate investigation.
- **Rollback** covers each approved rollback release, its evaluated GitOps
  module list, the repository revisions it will serve and their dependencies.
  Verify the immutable artifact, revision annotation and layer bytes. A tag or
  a successful publish does not identify the release currently serving users.
- **Backups** covers retained restore points and independently stored module
  copies. Use operator-provided manifests of required versions and digests.
  An absent manifest leaves this scope incomplete. Keep state, repository
  names, credentials and backup contents out of CI and published records.

For a lost but previously published version, recover the original bytes by
digest. Never substitute a rebuild. If the original cannot be recovered,
publish a new version through a separately reviewed release and migrate
dependents. For a version conclusively skipped by publication, see #226 for
isolated source staging. Keep any proposed catalog change separate until
all three scopes have been reconciled and a disconnected restore has passed.

## Record and verify

The operator prepares a private directory with a reviewed record, the exact
catalog and local OCI blobs. Use a trusted copy of this tool outside Tartan,
with the expected revision and record digest obtained independently. Run
the export against the authenticated release's standalone deployment file.

```sh
umask 077
CUE_REGISTRY=none cue -C / export - -e modules < "$WORK/gitops/forge.cue" > "$KIT/catalog.json"
bun "$KIT/modules.ts" "$REV" "$RECORD_SHA256" "$KIT/record.json" "$KIT/catalog.json" "$KIT"
```

The record uses the following fields. The example deliberately cannot pass.
Replace the placeholders with reviewed identifiers. Hash the exact catalog
bytes. Deduplicate each scope's fully qualified version pins. Supply one
manifest digest per pin in the union of the catalog and the three sets.
A reviewer must confirm completeness, including any genuinely empty set.

```json
{
  "format": 1,
  "revision": "<40 lowercase hex digits>",
  "catalog": "sha256:<64 lowercase hex digits>",
  "live": {"complete": false, "pins": ["tartan.rawkode.academy/pulls@v0.5.2"]},
  "rollback": {"complete": false, "pins": []},
  "backups": {"complete": false, "pins": []},
  "manifests": [
    {"module": "tartan.rawkode.academy/pulls@v0.5.2", "digest": "sha256:<64 lowercase hex digits>"}
  ]
}
```

For each module preserve the exact OCI manifest, configuration, ZIP and
module file at `blobs/sha256/<hex>` under the kit directory. Confirm the
name, version and digest against independent release provenance before
approving the record. Keep each file below the forge's 64 MiB limit.
The offline command hashes the files, checks sizes and descriptor types,
executes no downloaded code and prints only counts and incomplete scopes.
Exit 1 indicates missing, corrupt or incomplete evidence. Exit 2 means
invalid input. Exit 0 verifies the supplied bytes and review inputs. It
cannot determine if a reviewer omitted a backup, certify the publisher,
load a guest or authorize retirement. Verify loading and rollback against
an isolated registry and forge before switching.

## Restore into an empty registry

This is an operator exercise. Never send the reviewed kit, private pins,
backup credentials or installed configuration to CI. Use a dedicated
Linux recovery machine with user namespaces enabled, Bubblewrap, a
merged `/usr`, coreutils, Bun and CUE. Verify the tool versions and
scripts independently. The rehearsal used CUE 0.18.0 and Bun 1.4.4.
Keep `modules.ts`, `registry.ts` and the two shell scripts together.
The synthetic smoke test also uses jq.

```sh
bash ./offline-registry.test.sh
bash ./offline-registry.sh "$REV" "$RECORD_SHA256" "$KIT"
```

The first command creates a local OCI fixture. Its `cue mod publish --out`
is a dry run. The test verifies a complete record, a missing version with
an incomplete review, a mislabeled release and a corrupt manifest.

The second command mounts the kit's record, catalog and blob directory
read-only, clears the environment and creates an isolated network with
only loopback. It refuses a corrupt source before copying. For valid
manifests, the source serves only the exact reviewed tags, digests and
blobs. The source rejects writes and credential headers. CUE mirrors the
packages and their dependencies into a new, in-memory registry.

The source then stops. Every tag, manifest and blob must match the
approved bytes in the destination. Missing tags must still be missing.
With a new home and no warm cache, a fresh CUE consumer per version runs
`cue mod tidy` and `cue export`. The drill checks Tartan v0 extension IDs
and versions, a type constraint for Tartan types and a sample project for
cuenv v0 schemas. An unrecognized package kind needs an explicit consumer.
No guest binary runs. The registry and temporary files vanish on exit.

Accept only a zero exit and a count summary with `ok: true`, no gaps and
one import per required module. A partial inventory can still exercise
the available packages. It exits nonzero. A timeout, missing summary,
namespace error, digest mismatch or consumer failure is never evidence
of recovery. A passing registry test still needs a separate exercise of
the host, actual installations, guests and rollback.

## Evidence on 25 December 2026

The public tree at `code.rawkode.dev` exposed 14 repositories and 94
projects. The monorepo was at `04576a1fb6f4c8e20028f24b66f1ad3bc244efd3`.
Read `GET /-/api/tree?flat=1`, then each repository's `code/refs`,
`config/status`, `extensions`, `projects`, root `tartan.cue` and
`cue.mod/module.cue` where present, and recheck the head. Applied commits
matched their heads and project discovery reported ready. Two project maps
were from earlier commits. The live installation metadata counted 10 Cuenv
Build 0.7.2, 82 Cuenv Build 0.8.0, one Pulls 0.3.0 and 13 Pulls 0.5.2.
Neither unavailable version appeared in those installations. This covers
only the public view and those two extensions.

The checkout lists 62 first-party modules and three external cuenv versions.
The #226 source check at `b12f0f36b93202d9e955aa3d47f24c7c32cad93a`
found the following two first-party manifests absent. Both also returned
404 from the forge. The other 63 manifests fetched from the forge matched
their upstream digests at GHCR or the CUE Central Registry. Their config,
ZIP and module file sizes and digests verified locally. The disconnected
check correctly exited 1 with 65 required, 63 verified, two missing,
zero corrupt and all three scopes incomplete.

| Missing version | Source history | Published successor |
| --- | --- | --- |
| Cuenv Build 0.4.0 | `69f7e7443e48850fe75de0535938972fb1afece3` | [50847098326](https://github.com/rawkode-academy/rawkode-academy/actions/runs/50847098326/job/156934085077) checked out `d9de5db426c4d87c84beb6d2adf5bcb376178bcc` and published 0.5.0 |
| Pulls 0.2.0 | `c8b574f48d110f801bc73e81ef4c732bb1019a65` and `e87dd5b3fb27babadfdad5755ce958c184364ddb` | [51005312360](https://github.com/rawkode-academy/rawkode-academy/actions/runs/51005312360/job/157471559853) checked out `cedfcc1a00f83859b888146dc1ed32004179097f` and published 0.3.0 |

In both histories the publishing script used each checked-out guest's
`tartan.json`. The first successor still requested Cuenv Build 0.4.0 in
the root configuration. Commit `a501f1993db45b28d00e1f3b9312be618cb5ce89`
records the resulting refusal, says that version never published and
changes the request to 0.5.0. Do not roll back to the refused configuration.
The Pulls source history is consistent with a skipped release. A 404 by
itself cannot establish that nothing has ever been published.

These archived `ghcr.io/rawkode-academy/tartan/gitops` manifests had matching
revision annotations and content-layer digests. The evaluated module lists
matched Git at each revision. These are sampled published artifacts. The
actual rollback set, private pins and backup manifests still need an operator.

| Revision | Artifact SHA-256 | Listed modules | Missing versions listed |
| --- | --- | ---: | --- |
| `d9de5db` | `84cc7964c7a42f4c6468d98a61c181079fd971bb0e10f86fe8bcd01229b3f9fc` | 22 | Cuenv Build 0.4.0 |
| `cedfcc1` | `d3f28a4fd2f0543a7a501ce98f0f146e6177c6f82ebdc3d9cd83704a3b5eff38` | 25 | Both |
| `c234676bf88ad4c652290658f4aaede4cc98cfac` | `61d2943bdbed9936a2c3f6ad5bf68d7a5f82144856ef4a6abc270bcf53247a06` | 65 | Both |

## Recheck on 26 December 2026

At `72364c73f697736f1206ca1001ffdf84d6cd618b`, all 14 visible
repositories had stable heads, matching applied commits and ready
project discovery. They exposed 95 projects, three of them with
earlier map commits. The installation counts were 10 Cuenv Build
0.7.2, 83 Cuenv Build 0.8.0, one Pulls 0.3.0 and 13 Pulls 0.5.2.
The reviewed root files and installation metadata showed no Cuenv
Build 0.4.0 or Pulls 0.2.0 in that public sample.

Four further GitOps artifacts passed the same annotation, layer and
source comparisons. The seven sampled catalogs together require 68
distinct versions, including both disputed versions.

| Revision | GitOps manifest SHA-256 | Listed modules |
| --- | --- | ---: |
| `99f3689ee592fc35d1fd913ce68774cd5bb5e82c` | `08fcc5236cfcc0dca00a24c6a92f15ba5fc7d943e2c05ebc43f0dd7ca987bce9` | 65 |
| `9881a10accfa58be96cdf6b45a55e29a1138831a` | `3fa758a0bacb6ed71911f9cec3dc6a06e4dbbc22a1289d8851ff69aec376e67c` | 67 |
| `39f437ded987505f9af878198c50f1254ba8d5cd` | `b78c02284b762bf59d6a9bc6f356a1a97a7d260217d19d29ac3530af9299a696` | 68 |
| `adb70e3fe8d0993ad0c657515db5ab07f41b2a32` | `394347a7bd54ff304420c75ceeda921c5570fcb43942933898389f16536e2a2f` | 68 |

The added Delivery 0.1.3, OpenSpec 0.4.0 and Pulls 0.6.0 manifests and
layers matched the upstream digests. A temporary HTTP 503, or a new
tag taking time to appear on the forge, is inconclusive. The Pulls
0.6.0 digest subsequently matched on both registries. The disconnected
verifier checked the earlier bytes again alongside these three new
entries. It returned exit 1 with 66 verified, two missing, zero corrupt
and all three scopes still incomplete. Keep both historical entries
until the operator reconciles the approved release and restore sets.

### Disconnected registry at #188

At `18fbd3dc4cd7048f9cebb899d87c67d2b8c8cc7d`, the
[mirror release](https://github.com/rawkode-academy/rawkode-academy/actions/runs/51893159056)
published GitOps manifest
`sha256:c0feee2662efcbb5cfecc92c67527d88c5c42c95fb1e99dea8b8075779670f9e`.
Its 69-entry catalog hashed to
`sha256:8b80c1f36964394d8714cefea71707547e952262cd11ee868ae478017abbb571`.
The new Cuenv Build 0.10.0 manifest matched
`sha256:78832f11fc4a0bd694f94e951f4b7fe42bdabf4daffe41fa1b93bfa69883083b`
on both public registries. Its availability does not prove activation.

The disconnected launcher verified 67 manifests and 201 descriptors.
After the source stopped, 237 destination lookups matched and 67 CUE
imports evaluated successfully. They covered 62 extension versions, two
type packages and three cuenv schema versions. A separate public sample
also unified nine sets of repository settings against the restored
packages. No extension was executed.

The drill exited 1 with two missing versions, zero corrupt packages and
all three scopes incomplete. Neither Cuenv Build 0.4.0 nor Pulls 0.2.0
was reconstructed. Keep the catalog unchanged pending private repository,
rollback and backup review.

### Why the branch rebuilds are insufficient

The modules task on [the Linux rehearsal](README.md#recover-the-linux-rehearsal-from-native-storage)
reported one identical, 13 different and zero new packages. It compares
the files of the current versions only. Differences are informational
for that rehearsal. Preserve every published version by original digest.

All 66 available ZIPs contained the same module files as the separately
stored layers. They contained three external cuenv packages, two first-party
types packages and 61 first-party extension versions. Each extension's
`tartan.json` ID and version matched its catalog entry, and all 146
listed migration files were present. To reproduce the structural check
on authenticated archives in an isolated, size-limited environment, read
`component.wasm` into `wasm-tools validate` on standard input. Do not
instantiate the component. Version 1.263.0 validated 60 distinct
components with sockets disabled. Kanban 0.4.0 and 0.4.1 share one
component, while their package identities remain distinct.

All 61 components contained build-machine paths. This alone cannot
explain the 13 differences or establish that the rebuilt code is
equivalent. Neither a valid component nor a branch rebuild can substitute
for provenance, linking, extension loading and restore tests.

### What to obtain from the backup operator

In this revision, `projects/rawkode.cloud/backups/backups.sh` pairs
`tartan-disks` with `tartan-bucket` by the same UTC job. Its Tartan
proof lists the three disk archives and compares sampled Git packs.
That check cannot establish which extension modules a restored forge
will serve. For each retained pair, verify the job match and archive
integrity in isolation, identify the associated release and project
maps, then collect the module pins and manifest digests from the restored
configuration and bucket. Include the union in the private record. Check
both deleted and private repositories represented by that restore point.
Never grant the CI task access to the backup store. A published backup
image alone supplies no restore evidence.
