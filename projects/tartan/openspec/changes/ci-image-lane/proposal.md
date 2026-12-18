## Why

Tartan's own CI (native cuenv CI on Namespace, rawkode-academy#2058) should build the Tartan image and push it to the forge's own registry, so the registry is tested by the forge that runs it. #2058 keeps the workload credential-free and lets only the trusted launcher report to Tartan. An image is too large to come back through the report channel, so the workload has to push it itself without getting a credential that can reach a real tag.

## What Changes

- An attempt gets a registry grant derived from its lease token. It may push and pull only `<repo>/ci/<attempt_id>` and the names under it, and only while the attempt is dispatching or running and inside its deadline.
- No other credential may push to a `ci/` name.
- When the attempt passes and its check moves, the ledger promotes each image under the quarantine that is tagged with the head commit and annotated with it as `org.opencontainers.image.revision` to the same name without the prefix, recording `promoted_from` on the events.
- The Namespace backend passes a `RegistryLogin` to the bootstrap. The bootstrap writes a Docker config and sets `DOCKER_CONFIG`, `TARTAN_CI_IMAGE_PREFIX` and `TARTAN_CI_REVISION` for `cuenv ci`.

## Impact

- Code: `tartan-forge` (`ci::registry`, `CiLedger::CheckRegistryGrant`, promotion, `Repo` `ListOciTagged` and `PromoteOciImage`), `tartan` (`registry_images` grant check), `tartan-attempt-bootstrap`, `tartan-runner-namespace`.
- Docs: Native CI "Images from CI", Images.
- Not yet: the `image` task and pipeline in `projects/tartan/env.cue`, and BuildKit in the pilot runner image.
