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
The Mirrors manifest declares which settings hold its destinations: `egress: from: ["mirrors.*.url"]`. When a configuration is applied, the host reads those URLs and stores their hosts and ports as the installation's allow list. It checks every push against that list. The component cannot change it, and a push to any other host is refused. The extension's settings schema already limits these fields to SSH remotes.

This replaces the earlier plan of an allow list in the manifest crossed with a grant in `forge.cue`, which made people state the same host three times.

### Private addresses are refused
Repository writers choose the hosts, so the host resolves each name, refuses loopback, link-local and private addresses, and connects to the address it checked. A deployment that mirrors to an internal Git server lists that host once in `forge.cue`.

### Host keys
Tartan ships the published host keys of GitHub, GitLab, Bitbucket and Codeberg. A mirror on another host gives its `host_key` in the same CUE block. Strict checking stays on.

### Three push modes
- `fast-forward`: plain pushes, no force and no leases. The mirror rejects a branch it cannot fast-forward and a tag that moved. Nothing on the mirror is overwritten or deleted.
- `force-with-lease`: rebased branches, moved tags and deletions are copied too, but only while the mirror still holds what Tartan last put there. A ref someone else changed on the mirror is rejected.
- `force`: branches and tags are overwritten and those the repository lacks are deleted, whatever the mirror holds.

The lease is the sha the mirror last confirmed for that ref, kept in the extension's tables so it survives restarts. It is never the sha Tartan had before a push, which caused the stale-lease failures of 2026-12-21. A ref with no confirmed sha, or whose lease is refused, is pushed plainly, so it can still fast-forward. A deletion is never sent without its lease.

The modes replace `force`, `prune` and the overwrite action an earlier draft proposed.

### The host pushes, the extension decides when
`git-push` is an effect. The host runs it in the background with the existing engine and answers with a `git.pushed` event, because a push can outlast a 10 second call and the key must stay out of the component.

## Risks / Trade-offs

- [In `fast-forward`, a rebased branch is rejected and a deleted one stays on the mirror] → The card names the rejected branches. `force-with-lease` copies both.
- [`force` deletes branches that exist only on the mirror] → It is opt-in per mirror and documented.
- [Jobs are lost on restart] → The next sweep pushes again.

## Migration Plan

1. Ship the host capabilities with core mirrors still running.
2. Publish Mirrors 0.1.0.
3. In one commit, replace `mirrors:` in the monorepo's `tartan.cue` with the installation, using `push: "force-with-lease"`, which is closest to how core mirrors behave today. The host moves the key `mirrors/<repo id>/<name>` to the installation, so GitHub's deploy key keeps working.
4. Remove core mirrors. Before this step, reverting that commit rolls back.
