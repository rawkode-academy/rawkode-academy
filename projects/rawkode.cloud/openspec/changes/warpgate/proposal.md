## Why

Private apps on the cluster have no way in for people. Today one is reached with `kubectl port-forward`, which needs a Kubernetes role. [Issue 3](https://code.rawkode.dev/rawkode-academy/monorepo/-/issues/3) asks for Warpgate as that way in, at `https://rawkode.cloud`, once Tartan has moved from Fly to the cluster. It has: `code.rawkode.dev` points at the cluster's two nodes and Cilium's Gateway answers for it.

Nothing is built. Approving this also approves the suggested answers to the five [open decisions](design.md), unless the review says otherwise.

## What Changes

- **Warpgate runs in the cluster.** Version 0.32.0, released with the platform bundle like the other services.
- **Its web interface is at `rawkode.cloud`.** That name has no address today. `access.rawkode.cloud` goes away.
- **People sign in with Rawkode Academy ID.** A role there decides what each person may open. Passwords are turned off.
- **One app to begin with.** Hubble, which shows the cluster's network traffic, at `hubble.rawkode.cloud`.
- **Its data is copied to R2 all the time.** A restart or the loss of a server loses about the last second.
- **The old server's files are removed.** `projects/rawkode.cloud/warpgate` was for a machine outside the cluster.

`kubectl` still goes straight to `kubernetes.rawkode.cloud`.

## Capabilities

### New Capabilities
- `private-access`: who gets in at `rawkode.cloud`, and what they can open.
- `warpgate-data`: what survives a restart, a lost server and a bad update.

### Modified Capabilities
- None. This is the project's first specification.

## Not part of this

- Databases through Warpgate. The cluster has none for people to use yet. The first one brings its own change, see [decision 4](design.md).
- SSH, RDP, VNC and `kubectl` through Warpgate. They stay off.
- A third server.

## Impact

- `infrastructure/warpgate`: a bucket, secrets and the cluster's right to read them. A project of its own, so applying it can't change a server.
- `projects/rawkode.cloud`: manifests, two Gateway listeners, the README and the workflow's Warpgate check. The OpenSpec tab, turned on by this pull request.
- `infrastructure/dns`: `rawkode.cloud` and `hubble.rawkode.cloud`. Merging applies them.
- `projects/rawkode.academy/identity`: the callback address of the client `rawkode-cloud-warpgate`, and its roles. Merging deploys it.
- Cost: a few megabytes in R2. In a trial Warpgate used 60 MB of memory and the copying 45 MB.
- [Five steps only David can do](design.md#steps-only-david-can-do).
