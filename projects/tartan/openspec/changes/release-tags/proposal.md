## Why

Tartan's own images will live in Tartan's registry, and Flux will take the cluster's settings from there. Flux needs one tag that always means "the current release". Today a passing run's images get only their commit as a tag. Commits have no order, so Flux can't follow them.

Nothing is built. Tartan can't release itself from its own registry without this.

## What Changes

- **A release tag.** A repository's `tartan.cue` can say that a tag, such as `release`, follows one image of one deploy pipeline. When a run of that pipeline passes on `main`, Tartan moves the tag to the image that run made.
- **Last, and only when complete.** The tag moves after every other image of the release is in place.
- **Only by a run.** Once the tag exists, no person, token or agent can push to it, nor to any other tag of that image.
- **Way back.** **Run again** on an earlier release moves the tag back to it.
- **A release isn't lost when main moves on.** Today a run publishes nothing if a newer commit reached main while it ran. A run that carries a release tag publishes anyway, because the environment lets through one at a time.

It is configured beside the environment's other rules:

```cue
extensions: "environments.tartan.rawkode.academy": {
	version: "0.3.0"
	settings: environments: production: tags: release: {
		project:  "tartan"
		pipeline: "release"
		image:    "tartan-release/gitops"
	}
}
```

## Capabilities

### New Capabilities
- `release-tags`: which run moves a release tag, when, and how to go back.

## Not part of this

- Following the tag. That is a line in Flux's settings, in `rawkode.cloud`.
- Going back while Tartan is down. That is done in the cluster by hand.
- Keeping images on the servers, and the emergency copy at ttl.sh.
- Version numbers, and deleting old images.
- Moving Tartan's release. That waits for its own approval.

## Impact

- Environments: one new setting, and one new part in its answer when the forge asks whether a run may start. Version 0.3.0.
- Forge: keeps that answer with the run, and moves the tag after the run's images.
- Registry: refuses a push to an image that has a release tag.
- Docs: Environments, Native CI and Images.
- It has to be live before the switch, so it goes out with one more release the old way, and one restart.
