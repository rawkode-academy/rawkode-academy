## Why

[OpenClaw](https://docs.openclaw.ai) is a personal assistant that runs on a server, remembers what it is told and works on a schedule. We want one on the cluster, with Rawkode Academy ID to sign in.

It is also a program that reads web pages written by strangers and acts on what a model makes of them. So this change is as much about what it can't reach as about running it.

Nothing is built. Approving this also approves the suggested answers to the six [open decisions](design.md), unless the review says otherwise.

## What Changes

- **OpenClaw runs in the cluster** in a namespace of its own, at `https://openclaw.rawkode.cloud`.
- **People sign in with Rawkode Academy ID, through Warpgate.** OpenClaw can't use an OpenID Connect provider itself. It does accept the name of a signed-in person from a proxy, and Warpgate already sends that.
- **One person uses it: David.** Everyone who gets into one OpenClaw shares its memory and accounts, and can administer it.
- **It chats, reads the web, remembers and runs on a schedule.** It can't run commands, use a browser or install add-ons.
- **It can't reach the rest of the cluster.** Not Tartan, not Kubernetes, not Warpgate, not the servers and not the private network.
- **An encrypted copy of its data goes to R2 every hour.**

## Capabilities

### New Capabilities
- `assistant`: who can use OpenClaw, what it can do and reach, and what survives a lost server.

### Modified Capabilities
- None. OpenClaw follows `private-access` as it is: an app under `rawkode.cloud` that opens only through Warpgate.

## Not part of this

- Commands. They need a separate pod to run in, and a change of their own ([decision 3](design.md)).
- Telegram or another chat app ([decision 4](design.md)).
- Access to Tartan, GitHub, email, calendars or any other account. Each one is a decision about what a tricked assistant may do.
- The OpenClaw apps for phones and computers. They can't sign in through Warpgate's page. The website works on a phone.
- A second user. That is a second OpenClaw.

## Impact

- `infrastructure/openclaw`, a new project like `infrastructure/warpgate`: a bucket, secrets and the cluster's right to read them. Applying it can't change a server.
- `projects/rawkode.cloud`: a namespace with OpenClaw, a Gateway listener, an app and a role in Warpgate, one more rule in Warpgate's network policy, and the README. Releasing it restarts Warpgate, a short interruption for Hubble.
- `infrastructure/dns`: `openclaw.rawkode.cloud`. Merging applies it.
- `projects/rawkode.academy/identity`: a role `openclaw` for Warpgate. Merging deploys it.
- Cost: the model runs on David's ChatGPT subscription, within a weekly limit he sets. The bucket costs cents.
- Memory: about 1.1 GB when idle in a trial, 1.5 GB at the start.
- [Five steps only David can do](design.md#steps-only-david-can-do).
