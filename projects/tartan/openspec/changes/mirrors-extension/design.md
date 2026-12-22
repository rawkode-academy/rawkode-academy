# Design

## Context

- Core mirrors push over SSH with a deploy key per mirror, sweep every 10 minutes, and since 842eed2 classify refusals and keep the mirror's own error lines.
- Components have no network and no Git, and each call has 10 seconds.
- Installation settings come from the configuration applied from the repository's main branch.

## Goals / Non-Goals

**Goals:** one CUE block configures a mirror completely; an installation reaches only the hosts that block names.

**Non-Goals:** pull mirrors, HTTPS tokens, general network access for extensions.

## Decisions

### Egress is worked out from the configuration
The Mirrors manifest declares which settings hold its destinations: `egress: from: ["mirrors.*.url"]`. The host reads those URLs from the applied configuration when a push is asked for, and again when it runs, and takes their hosts and ports as the allow list. Nothing is stored, so nothing can go stale. The component cannot change it, and a push to any other host is refused. The extension's settings schema already limits these fields to SSH remotes.

This replaces the earlier plan of an allow list in the manifest crossed with a grant in `forge.cue`, which made people state the same host three times.

### Private addresses are refused
Repository writers choose the hosts, so the host resolves each name, refuses loopback, link-local and private addresses, and connects to the address it checked. A deployment that mirrors to an internal Git server lists that host's key under the existing `mirrors: known_hosts` in `forge.cue`, which also allows its address.

### Host keys
Tartan ships the published host keys of GitHub, GitLab, Bitbucket and Codeberg. A mirror on another host gives its `host_key` in the same CUE block. Strict checking stays on.

### Only the default branch, unless others are named
A mirror copies `main` unless `branches` lists others, as names or the start of some followed by `*`. Contributors' branches therefore stay off GitHub, where their workflow files would run. Tags go along when their commit is on a copied branch, because a tag would otherwise publish the commits of a branch that was left out.

The host applies the list, since it has the refs. What the repository has and the list leaves out is never touched on the remote, in any mode, so shortening the list deletes nothing.

### Three push modes
- `fast-forward`: plain pushes, no force and no leases. The mirror rejects a branch it cannot fast-forward and a tag that moved. Nothing on the mirror is overwritten or deleted.
- `force-with-lease`: rebased branches, moved tags and deletions are copied too, but only while the mirror still holds what Tartan last put there. A ref someone else changed on the mirror is rejected.
- `force`: branches and tags are overwritten and those the repository lacks are deleted, whatever the mirror holds.

The lease is the sha the mirror last confirmed for that ref, kept in the extension's tables so it survives restarts. It is never the sha Tartan had before a push, which caused the stale-lease failures of 2026-12-21. A ref with no confirmed sha, or whose lease is refused, is pushed plainly, so it can still fast-forward. A deletion is never sent without its lease.

The modes replace `force`, `prune` and the overwrite action an earlier draft proposed.

### The host pushes, the extension decides when
`push` is part of the `git` import and uses the queue of `update` and `create-tag`. The host lists the repository's refs itself, so the component supplies only the leases. The host runs the push in the background with the existing engine and answers with a `git.pushed` event, because a push can outlast a 10 second call and the key must stay out of the component.

## Risks / Trade-offs

- [In `fast-forward`, a rebased branch is rejected and a deleted one stays on the mirror] → The card names the rejected branches. `force-with-lease` copies both.
- [`force` deletes tags and covered branches that exist only on the mirror] → It is opt-in per mirror and documented.
- [Branches the built-in mirror copied stay on GitHub after the switch] → Deleting them there is a one-off by hand.
- [An answer never arrives] → After two hours the extension stops waiting for it, and the next sweep pushes again.

## Migration Plan

1. Ship the host capabilities with core mirrors still running.
2. Publish Mirrors 0.1.0.
3. In one commit, replace `mirrors:` in the monorepo's `tartan.cue` with the installation, using `push: "force-with-lease"`, which is closest to how core mirrors behave today. The host moves the key `mirrors/<repo id>/<name>` to the installation, so GitHub's deploy key keeps working.
4. Remove core mirrors. Before this step, reverting that commit rolls back.
