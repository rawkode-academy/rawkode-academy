## Why

[OpenClaw](https://docs.openclaw.ai) is a personal assistant that runs on a server, remembers what it is told and works on a schedule. We want one on the cluster, with Rawkode Academy ID to sign in.

It is also a program that reads web pages written by strangers and acts on what a model makes of them. So this change is as much about what it can't reach as about running it.

The first version was approved on 27 December 2026, with two different answers: it must be able to run commands, and David uses it only on the web or in its Android app. This version works those in. Approving it also approves the suggested answers to the two [open decisions](design.md#open-decisions) that they raise.

## What Changes

- **OpenClaw runs in the cluster** in a namespace of its own, at `https://openclaw.rawkode.cloud`.
- **People sign in with Rawkode Academy ID, through Warpgate.** OpenClaw can't use an OpenID Connect provider itself. It does accept the name of a signed-in person from a proxy, and Warpgate already sends that.
- **One person uses it: David.** Everyone who gets into one OpenClaw shares its memory and accounts, and can administer it.
- **It chats, reads the web, remembers and runs on a schedule.** It can't use a browser or install add-ons.
- **It runs commands in a second pod**, which holds no secrets and none of its memory. Never next to its own process.
- **David uses it on the web or in its Android app.** Both sign in through Warpgate.
- **Neither pod can reach the rest of the cluster.** Not Tartan, not Kubernetes, not Warpgate, not the servers and not the private network.
- **An encrypted copy of its data goes to R2 every hour.**

## Capabilities

### New Capabilities
- `assistant`: who can use OpenClaw, what it can do and reach, and what survives a lost server.

### Modified Capabilities
- None. OpenClaw follows `private-access` as it is: an app under `rawkode.cloud` that opens only through Warpgate.

## Not part of this

- Telegram or another chat app.
- Access to Tartan, GitHub, email, calendars or any other account. Each one is a decision about what a tricked assistant may do.
- The phone's camera, location, notifications and screen. The Android app can offer them to OpenClaw, but they are not needed to chat.
- The OpenClaw apps for iPhone and computers.
- A second user. That is a second OpenClaw.

## Impact

- `infrastructure/openclaw`, a new project like `infrastructure/warpgate`: a bucket, secrets and the cluster's right to read them. Applying it can't change a server.
- `projects/rawkode.cloud`: a namespace with OpenClaw and the pod for commands, a small image for that pod, a Gateway listener, an app and a role in Warpgate, one more rule in Warpgate's network policy, and the README. Releasing it restarts Warpgate, a short interruption for Hubble.
- `infrastructure/dns`: `openclaw.rawkode.cloud`. Merging applies it.
- `projects/rawkode.academy/identity`: a role `openclaw` for Warpgate. Merging deploys it.
- Cost: the model runs on David's ChatGPT subscription, within a weekly limit he sets. The bucket costs cents.
- Memory: about 1.1 GB when idle in a trial, 1.5 GB at the start. The pod for commands uses next to nothing until a command runs, and at most 2 GB.
- [Five steps only David can do](design.md#steps-only-david-can-do).
