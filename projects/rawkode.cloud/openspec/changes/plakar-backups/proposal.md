## Why

Each service on the cluster looks after its own backups. Tartan's database engines write an archive every hour, and Warpgate will copy its database with Litestream. The cluster's own database has no backup. [Issue 5](https://code.rawkode.dev/rawkode-academy/monorepo/-/issues/5) asks for [Plakar](https://plakar.io) for all of it, so there is one place to look, one way to restore and one alarm.

Nothing is built. Approving this also approves the suggested answers to the seven [open decisions](design.md), unless the review says otherwise.

## What Changes

- **One encrypted store for every backup**, with a provider that doesn't hold the originals. Nothing in it can be changed or deleted for 30 days.
- **A backup every hour** of Tartan, Warpgate and the cluster's database. Hourly ones are kept for 2 days, daily ones for 30 days and monthly ones for a year.
- **A restore every week**, by itself, into an empty place. A backup counts only if it can be read back.
- **An alarm from outside the cluster** when a backup or a restore is late. It becomes an issue in Tartan.
- **The current backups stay** until a restore from Plakar has worked. Warpgate's Litestream stays for good, because Warpgate starts from its copy.

## Capabilities

### New Capabilities
- `backups`: what is backed up, how old a backup may be, who can read or delete it, how a restore is proven and who hears of a failure.

### Modified Capabilities
- None. `warpgate-data` stays as it is.

## Not part of this

- The state of `cuenv infrastructure`, which holds what is needed to rebuild the servers. It is in R2 and not on the cluster, and nothing in the cluster should be able to read it. It needs a change of its own.
- Data that isn't on the cluster, such as Academy's databases at Cloudflare.
- Tartan's rehearsal, node metrics and caches. They can be lost.
- A third server.

## Impact

- `infrastructure/backups`, a new project: the store, the keys to it, read-only keys for the two buckets, and the cluster's right to read those secrets. It is apart from `projects/rawkode.cloud` so that applying it can't change a server.
- `projects/rawkode.cloud`: a namespace `backups` with its jobs, an image with Plakar, and the README. The last step also changes the servers' configuration, by one setting.
- `projects/tartan`: nothing. Its engines aren't restarted.
- Cost: a Scaleway bucket at about €0.015 per GB a month (list price). The size of Tartan's bucket has to be measured first.
- [Four steps only David can do](design.md#steps-only-david-can-do).
