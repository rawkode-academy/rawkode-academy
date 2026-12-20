# Design: keep identity records out of the public repo

Status: proposal for review. Tracks
[rawkode/dern#55](https://github.com/rawkode/dern/issues/55) (S27). It changes
where records live and how contacts find each other, so it needs sign-off
before any code, and it should land before records are frozen for v1.

## Problem

Today every Dern account writes four record kinds to its **public** atproto
repo through `Publisher` (`crates/dern-core/src/ports.rs`):

| Record | NSID | What a public observer learns |
| --- | --- | --- |
| Root | `academy.rawkode.dern.root` | The account uses a secrets manager, and when it started |
| Root rotation | `academy.rawkode.dern.rootRotation` | When it rotated its root, which suggests a lost kit or a compromise |
| Device | `academy.rawkode.dern.device` | How many devices it has, of which kinds, and when each was added |
| Revocation | `academy.rawkode.dern.revocation` | When devices were lost or removed |

The optional `_dern.<handle>` TXT record says the same in DNS. A crawler or
firehose consumer collects all of it without signing in. Vault contents,
members and items already live in permissioned spaces and are not public.

## Goal

After `dern init`, pairing, sharing a vault and revoking a device, the
account's public `describeRepo`, `sync.getRepo`, firehose events and DID
document show nothing that says it uses Dern. The PDS operator still sees
everything it sees today; this design does not try to hide anything from it.

## Proposal

### 1. A private identity space per account

Each account gets one space of a new type,
`academy.rawkode.dern.identity`, on its own PDS. Only the account's own
devices are members. The four record kinds above move into it unchanged:
same lexicons and signatures, new location. Its space key is fixed per
account (for example `self`), so a device that knows only the DID and can
sign in finds it. The OAuth scope gains `space:academy.rawkode.dern.identity`
and drops the four `repo:` scopes.

This serves the account's own devices: pairing, `dern recover`, device
revocation and root rotation read and write here.

### 2. Identity copies in every vault space

Other accounts can no longer read your identity space, yet a vault member must
verify the device certificates that signed items, envelopes and membership
entries. So each member also writes its current identity chain (root, the
rotation chain, every device certificate and every revocation) as records
into each vault space it belongs to, under its own repo in that space. The
space's permissions already limit readers to members.

Readers verify the chain exactly as they verify the public one today
(`cert::verify_chain`), keyed by the root fingerprint they pinned. Nothing
about trust changes; only the source of the records does.

When a device is added or revoked, or the root rotates, the account updates
its identity space first and then every vault space it is in. A device that
is offline catches up on its next sync, as the outbox does today.

### 3. Contacts by invite, not by lookup

`dern contacts add`, `vault share` and `vault invite` today fetch the other
account's public root. Instead:

- An invite (`academy.rawkode.dern.invite`, already in the vault space) carries
  the inviter's root key and the invitee is shown its fingerprint to compare
  out of band, as now.
- The invitee answers by writing its own identity chain into the vault space
  when it joins; the owner compares that fingerprint before the first key is
  wrapped to it, as `confirm_account` does today.
- Sharing with someone you have never shared with needs one round trip:
  invite first, wrap keys after they join. That is the cost of not being
  findable.

### 4. Opt-in discoverability

Keep publishing to the public repo and `_dern.<handle>` as an explicit
choice (`dern account publish --public`), for people and teams who want to be
found. Off by default. Turning it off deletes the public copies.

## What must not get weaker

| Property today | How it holds after the change |
| --- | --- |
| A revoked device cannot write again | Revocations are in the identity space and in every vault space. Devices remember every revocation they have seen (`RollbackStore`) and never forget one, so a host that later hides it gains nothing. |
| A host cannot resurrect a revoked device by withholding the revocation from one vault space | The author's own devices republish revocations into each vault space on every sync. Root-bound vouching (`DeviceRecord.issuer`, cascade revocation) still applies. A reader that has never seen the revocation is no worse off than today, where a public-repo host can also withhold it. |
| A forged root is rejected | Pinning is unchanged: by fingerprint after out-of-band comparison, or DNSSEC-checked `_dern` for those who opt in. |
| Fresh-device recovery works with only the kit | The device signs in, opens `academy.rawkode.dern.identity/self`, and verifies the root against the kit. If the account lost every device and the identity space is gone, the kit still recreates the root and republishes. |

## Migration

1. New clients read identity records from the identity space, then vault
   spaces, then the public repo, and accept whichever chain verifies against
   the pinned root.
2. `dern account migrate-identity` creates the identity space, copies the
   records, writes copies into each vault space, and then deletes the public
   records and the DNS anchor (unless publishing was opted into).
3. After one release, new accounts never write public records.

## Testing

- Devnet test: after `dern init`, pairing, sharing and a revocation, the
  public `describeRepo` and `sync.getRepo` list no `academy.rawkode.dern.*`
  collection, and the DID document is unchanged.
- Scenario tests in `engine/tests.rs` against a malicious network: a host that
  hides a revocation from one vault space still cannot get a revoked device's
  write accepted by a reader that saw it anywhere; a host that serves a stale
  identity copy in a vault space is caught by the rollback marks.
- `specs/certs.qnt`: add the per-space copies and a host that withholds per
  space, with the must-fail check still failing.

## Open questions

1. Do atproto spaces allow a fixed, well-known space key per account, and can
   a fresh device list its own spaces with only an OAuth sign-in?
2. Should the identity space also hold the account index and contacts, which
   today are internal items in the personal vault?
3. How long should public copies linger for old clients before deletion?
4. Is one round trip for first contact acceptable for team onboarding
   ([rawkode/dern#37](https://github.com/rawkode/dern/issues/37)), or do teams
   need an opt-in directory?
