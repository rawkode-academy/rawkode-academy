# Design: keep identity records out of the public repo

Status: the privacy requirement is approved. The architecture is not chosen
yet. This note compares two ways to distribute identity records and
recommends one for sign-off. Tracks
[rawkode/dern#55](https://github.com/rawkode/dern/issues/55) (S27). It should
land before records are frozen for v1.

## Problem

Today every Dern account writes four record kinds to its **public** atproto
repo through `Publisher` (`crates/dern-core/src/ports.rs`):

| Record | NSID | What a public observer learns |
| --- | --- | --- |
| Root | `academy.rawkode.dern.root` | The account uses a secrets manager, and when it started |
| Root rotation | `academy.rawkode.dern.rootRotation` | When it rotated its root, which suggests a lost credential or a compromise |
| Device | `academy.rawkode.dern.device` | How many devices it has, of which kinds, and when each was added |
| Revocation | `academy.rawkode.dern.revocation` | When devices were lost or removed |

The optional `_dern.<handle>` TXT record says the same in DNS. A crawler or
firehose consumer collects all of it without signing in. Vault contents,
members and items already live in permissioned spaces and are not public.

## Requirement (approved)

Identity is private by default. After `dern init`, pairing, sharing a vault
and revoking a device, the account's public `describeRepo`, `sync.getRepo`,
firehose events, DID document and DNS show nothing that says it uses Dern.
The PDS operator still sees what it sees today; this design does not try to
hide anything from it.

Deleting records that were already published does not undo that disclosure.
The firehose and any archive of it keep them. Migration stops future
disclosure only, and the docs and migration command say so.

## Constraints any option must meet

- **Readers cannot write.** A `reader` member has no write access to a vault
  space (`put_members` sets `write: role.can_write()`), and that must stay.
  So no design may need a reader to publish into a vault.
- **Invites come before access.** Today `vault invite` shares the vault and
  then creates the invite. A design that needs the invitee's identity before
  any key is wrapped must reorder that, not assume it.
- **One authority for revocation.** A revocation should be one publication in
  one place, so there is a single thing to check for freshness.
- **Recovery is passkey-based.** Account recovery uses WebAuthn PRF envelopes
  (`.passkeyRecovery` in the personal vault, see
  [passkey-recovery.md](../passkey-recovery.md)), not a printed kit. Recovery
  must still work on a fresh device with only a sign-in and a passkey.

## Option A: copy the identity chain into every vault space

Each member writes its root, rotation chain, device certificates and
revocations into every vault space it belongs to, plus a private identity
space for its own devices.

| | |
| --- | --- |
| For | Readers of a vault find every member's chain in the vault they already read. No new permissions to manage. |
| Against | Readers cannot write, so they cannot publish their chain: readers would need a write exception or could not be verified. |
| Against | N vaults means N copies to keep in step. A device added or revoked must be written to every vault, and an offline device leaves some copies stale. |
| Against | Each copy is a separate place a host can serve stale state from. Rollback marks catch going backwards from what a reader has seen, but say nothing to a reader that has never seen a revocation. |
| Against | The join flow must change so the invitee writes its chain before keys are wrapped. |

## Option B: one account-owned identity space with read grants (recommended)

Each account owns one memberspace of a new type,
`academy.rawkode.dern.identity`, with a fixed space key (`self`). The four
record kinds move into it unchanged: same lexicons and signatures, new
location.

- The account's own devices are writers.
- Trusted contacts are added as **read-only** members
  (`{"read": true, "write": false}`), which memberspaces already support.
- Readers of a vault verify a member's chain by reading that member's
  identity space, as they read the public repo today, then run
  `cert::verify_chain` against the root fingerprint they pinned. Nothing
  about trust changes; only where the records come from and who may read
  them.

| | |
| --- | --- |
| For | One authoritative location per account. Adding or revoking a device is one publication. |
| For | Nobody writes into anyone else's space, so readers need no write access to anything. |
| For | Fewer places for stale state: one space per account to check, not one per vault. |
| Against | The account must manage read grants: grant on share or contact add, and decide whether to remove a grant when the last shared vault goes. |
| Against | Contacts see the whole device list (kinds, add dates), not only what a vault needs. Device metadata should be kept to what verification needs. |
| Against | Sharing with a new contact needs their grant to you and yours to them before keys are wrapped: one extra round trip. |

### How sharing works under B

1. Alice invites Bob. The invite (`academy.rawkode.dern.invite`) carries
   Alice's root fingerprint, and Alice grants Bob read access to her identity
   space. No vault key is wrapped yet.
2. Bob accepts, grants Alice read access to his identity space, and compares
   Alice's fingerprint out of band, as now.
3. Alice reads Bob's identity space, compares Bob's fingerprint
   (`confirm_account`), and only then wraps the vault key to Bob and adds
   him to the vault with his role. A reader role stays read-only.

This replaces today's "share, then invite" order.

### Revocation freshness

Neither option makes revocation fresh against a host that withholds records,
and this design does not claim it does. What B gives:

- One place to look, so a client can require that it read the author's
  identity space within a bounded time before accepting a new write from
  that author (a freshness window, policy in `dern-session`).
- Rollback marks (`RollbackStore`) still stop a host from hiding a
  revocation a reader has already seen.
- A reader that has never seen a revocation, and whose host withholds it,
  is exposed. That is true of the public repo today too. Root-bound vouching
  (`DeviceRecord.issuer`, cascade revocation) still limits what a revoked
  device can do once any reader sees the revocation.

### Recovery

`dern recover` on a fresh device signs in with OAuth, lists its own spaces
(authenticated `listSpaces` includes owned spaces), opens
`academy.rawkode.dern.identity/self`, and verifies the root against the
passkey-unlocked root key from `.passkeyRecovery`. If the identity space is
lost, the recovered root key re-creates it and republishes the root and a
fresh device certificate. No step needs a public record.

## Decisions on the open questions

| Question | Decision |
| --- | --- |
| Fixed space key per account? | Yes, `self`. `createSpace` accepts one and authenticated `listSpaces` returns owned spaces. |
| Move contacts and the account index into the identity space? | No. They stay encrypted in the personal vault. |
| Public-copy migration window? | None for new accounts. One release for existing accounts, with an explicit `dern account migrate-identity`. |
| Extra onboarding round trip? | Acceptable. No team directory until there is demand for one. |

Opt-in discoverability (`dern account publish --public` and `_dern.<handle>`)
stays possible but is not built until someone asks for it.

## Migration

1. New clients read identity records from the identity space first, then the
   public repo, and accept whichever chain verifies against the pinned root.
2. `dern account migrate-identity` creates the identity space, copies the
   records, grants read access to every account the user shares a vault with,
   and then deletes the public records and the `_dern` TXT record. It warns
   that earlier publication cannot be undone.
3. New accounts never write public records. One release later, clients stop
   reading the public repo.

## Testing

Acceptance tests (devnet), each asserted explicitly:

- After `dern init`, pairing, sharing with a reader and a writer, and a
  revocation, the public `describeRepo` and `sync.getRepo` list no
  `academy.rawkode.dern.*` collection.
- A firehose subscriber running through the same steps sees no
  `academy.rawkode.dern.*` commit for the account.
- No `_dern.<handle>` TXT record is created, and the DID document is
  unchanged.
- A reader member verifies the writer's items without any write access to
  any space.

Scenario tests in `engine/tests.rs` against a malicious network:

- A host that withholds a revocation from an identity space still cannot get
  a revoked device's write accepted by a reader that saw the revocation.
- A host that serves an identity space older than the reader's rollback mark
  is refused.
- A reader without a grant to the author's identity space cannot verify the
  author, and refuses rather than falling back to anything unverified.

`specs/certs.qnt`: model the identity space as the single source and a host
that withholds it, with the must-fail check still failing.

## Next step

Sign-off on Option B, or a request for a deeper comparison. Code starts only
after that.
