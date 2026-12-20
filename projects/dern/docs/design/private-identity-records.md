# Design: keep identity records out of the public repo

Status: the privacy requirement is approved. Option B below is the
recommended architecture. This revision answers the review of
8f72704 (verification path, multi-member grants, recovery bootstrap,
migration cutover, invitations and grant removal, account lifecycle). It
needs sign-off before any code is written. Tracks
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
- **Invites come before access.** An invitee cannot read anything in a vault
  before it is added, so nothing it needs before then may live in the vault.
- **One authority for revocation.** A revocation is one publication in one
  place, so there is a single thing to check for freshness.
- **Recovery is passkey-based.** Account recovery uses WebAuthn PRF envelopes
  (`.passkeyRecovery` in the personal vault, see
  [passkey-recovery.md](../passkey-recovery.md)), not a printed kit.
- **Verification does not weaken.** Moving records must not bypass pinned
  roots, verified rotations or remembered revocations.

## Options

**Option A: copy the identity chain into every vault space.** Readers cannot
write, so they could not publish their chain; N vaults means N copies to keep
in step; each copy is another place to serve stale state; the join flow would
need the invitee to write before keys are wrapped. Not recommended.

**Option B: one account-owned identity space with read grants
(recommended).** Each account owns one memberspace of a new type,
`academy.rawkode.dern.identity`, at the fixed space key `self`. Its own
devices write; other accounts are read-only members. One location per
account, nobody writes into anyone else's space, and readers need no write
access. The rest of this note specifies B.

## B1. What the identity space holds

- The four existing record kinds, unchanged: same lexicons, same signatures.
- A new `academy.rawkode.dern.identityHead` record, rkey `self`: a
  monotonically increasing `seq`, a SHA-256 digest over the sorted record
  digests of every identity record in the space, the previous head's digest,
  and a signature by the root key or by a full device that counts at that
  point. Every identity change (add, vouch, revoke, rotate) rewrites the head.

The space address is derivable from the DID alone
(`at://<did>/academy.rawkode.dern.identity/self`), so nobody needs
`listSpaces` to find it. Whether the caller may read it is the PDS's
permission check.

## B2. Verification (review point 1)

The verifier is the existing `Engine::verified_account` path, not
`cert::verify_chain`. `verify_chain` deliberately ignores revocations,
rotations and pins (`cert.rs`, "without revocations") and stays limited to
pairing and machines, which cannot see revocations.

What changes is only where `Network::account_records` reads from:

1. Read the identity space (records and head) instead of the public repo.
2. Check the head: its signature verifies against the account as
   `VerifiedAccount::verify` computes it, and its digest matches the records
   served. A missing or mismatching head refuses the account.
3. Run `VerifiedAccount::verify(did, records, pinned, remembered)` exactly as
   today, then the existing side effects: `set_pinned_root` on a verified
   rotation, `remember_revocations` for pinned accounts, `cache_account`.
4. Check the new rollback marker (below), then record the new head.

New rollback marker, separate from everything `RollbackStore` holds today:

```text
identity_head(did) -> Option<(seq, digest)>
observe_identity_head(did, seq, digest)
```

It refuses a head with a lower `seq` than the one stored, and a head with
the same `seq` but another digest (a fork). It is kept for every account this
device has verified, pinned or not, and it is part of what a purge clears.
Remembered revocations still apply on top, so a host that rolls the space
back below a revocation the reader saw is refused twice over.

## B3. Grants and multi-member vaults (review point 2)

Only a space's owner can add members to it, so every account provisions
grants to its own identity space. The rule is declarative and reconciled on
every sync by each of the account's full devices:

> My identity space's readers = every member of every vault I belong to
> ∪ my confirmed contacts ∪ the recipients of my pending invitations.

Adding a grant is idempotent; removing one happens only when a DID leaves
all three sets (B5).

**Root confirmation.** Today the membership log maps DID → role and binds no
root, so a non-authority member's root is verified but never pinned. B makes
the binding explicit, which is a protocol change:

- A membership entry gains `anchors: DID → root fingerprint` for every
  member. The authority writes the fingerprint it confirmed
  (`confirm_account`, short code or comparison) when it admits a member, and
  a rotation of that member's root is carried forward by the next entry the
  authority signs after verifying the rotation.
- Every other member accepts a member's root only if it matches that
  member's anchor in the newest accepted entry, or follows from it by a
  verified rotation chain. This is a vault-scoped pin: trust in the vault's
  confirmed authority extends to the members it vouches for, and only for
  that vault.
- `specs/membership.qnt` gains the anchors; its must-fail check gets a
  variant where a host substitutes a member's root.

**Admission.** The authority must verify the invitee before wrapping a key,
so the invitee grants the authority read access when it accepts (B4). After
admission:

- The new member reconciles on its next sync and grants every existing
  member.
- Each existing member's device grants the new member on its next sync.

**Unavailable members.** Until a member's grant arrives, others cannot read
its identity space. The rules follow what `sync.rs` already does for members
without a repository:

- Reading: an author whose account cannot be verified is handled as today
  when a member's PDS cannot be reached: its records are left out of the
  view with a warning. Nothing falls back to unverified data.
- Sensitive writes (wrapping a key, rotating, changing membership) still
  require every member to verify, including members without a repository.
  A member whose grant is missing blocks them with a clear error ("waiting
  for Bob's device to sync"), exactly as a member whose PDS is down does
  today. Item writes that only need the writer's own chain proceed.
- Removing an unreachable member remains possible: removal needs the
  authority's signature, not the removed member's identity.

**Test.** Extend the existing three-account engine test: Alice (owner) adds
Carol as writer and then Bob as reader. Assert that Bob cannot verify Carol
until Carol has synced and granted him, that Bob then verifies Carol's items
against the anchor Alice wrote, and that Carol's rotation and a key rotation
by Alice both go through only once every grant is in place. The devnet test
does the same with real grants.

## B4. Invitations (review point 5)

The current invite record lives in the vault and its name is sealed with the
vault key, so the invitee cannot read it before access. B replaces it with a
pre-access channel, reusing the mechanism the teammate short code already
ships (`academy.rawkode.dern.introduction`, docs/contact-verification.md):

1. Alice creates an **invitation space**,
   `academy.rawkode.dern.invitation`, keyed by the pair's session id (the same
   derivation as introductions, so both sides can find it without
   `listSpaces`). She grants Bob read and write on it and read on her
   identity space.
2. Alice writes an `invitationOffer` in her own repo in that space: vault
   reference, role, expiry, her root fingerprint, signed by her device. The
   vault name is not sent until access, so nothing secret crosses the channel.
3. Bob learns about it from a `dern://join` link (first contact) or by
   checking the pair's invitation space for each confirmed contact (later
   invites). Neither needs `listSpaces`.
4. Bob accepts by granting Alice read on his identity space and writing an
   `invitationAcceptance`. If either side has not pinned the other, they run
   the short code in the same exchange.
5. Alice verifies Bob through B2, writes the membership entry with Bob's
   anchor, wraps the key and adds him to the vault space. Then she deletes
   the invitation space.

**Cleanup.**

| Case | What happens |
| --- | --- |
| Declined | Bob writes `invitationDecline`; Alice's next sync deletes the space and drops Bob from "pending invitations". |
| Expired or abandoned | Offers carry an expiry (default 7 days). Alice's sync deletes expired spaces. Bob ignores an expired offer even if the space still exists. |
| Accepted | Alice deletes the space after admission. |
| Bob removed from the last shared vault | Bob leaves the grant set unless he is still a confirmed contact; the grant is removed on the next sync. |
| Contact removed | Same, unless Bob is still a member of a shared vault. |

Removing a grant stops future reads. It does not undo what Bob already read,
and the docs say so.

## B5. Revocation freshness

Neither option makes revocation fresh against a host that withholds the
newest records, and this design does not claim so. B gives:

- One place to look, so a client can require that it read an author's
  identity head within a bounded time before accepting a new write from that
  author (a freshness window, policy in `dern-session`).
- The identity-head rollback marker (B2) and remembered revocations stop a
  host from hiding a revocation or a newer head this reader has seen.
- A reader that has never seen a revocation, and whose host withholds it,
  is still exposed, as with the public repo today. Root-bound vouching
  (`DeviceRecord.issuer`, cascade revocation) limits what a revoked device can
  do once any reader sees the revocation.

## B6. Recovery (review point 3)

Recovery today verifies the root from published records before it selects
and opens the recovery set (`recover_with_passkey`). B gives it two
independent bootstraps and a defined restoration:

**Root bootstrap without the identity space.** Each passkey envelope is
XChaCha20-Poly1305 under a key derived from the PRF result, with the account
signing root in its associated data. Opening one envelope therefore
authenticates that root: only someone holding the passkey can produce a
ciphertext that opens with that root in the AAD. The recovered account keys
must also derive that same root key. So on a fresh device:

1. Sign in, open the personal vault snapshot, take the recovery set.
2. Open an envelope with the passkey. The root in its AAD, confirmed by the
   recovered keys, is the bootstrap root. If the user typed or scanned an
   expected fingerprint, it must match too.
3. Verify the recovery set's signature against that root, then continue as
   today.

**Authenticated identity snapshot.** Each identity change also writes an
`identitySnapshot` into the personal vault: every identity record verbatim,
the current head and the current grant list, signed with the root and sealed
like any personal-vault item. It is the restoration source.

**Restoration when the identity space is missing or unreadable:**

1. Verify the snapshot against the bootstrap root through
   `VerifiedAccount::verify` (rotations, vouching, revocations).
2. If this device has an identity-head marker for the account, the snapshot
   head must not be older.
3. Recreate `academy.rawkode.dern.identity/self` with the snapshot's records
   unchanged. Historical signers, rotations, revocations and vouches come
   back exactly as signed.
4. Re-grant from the snapshot's grant list, then reconcile (B3).
5. Write a new head, `seq` + 1, chained to the snapshot's head, so other
   readers' markers accept it as an extension.

**Guarantee, stated in the docs.** Restoration brings back the newest
identity state the host still serves in the personal vault. A fresh device
has no marker of its own, so if the host serves an older snapshot,
restoration can lose identity changes made after it. Other members' markers
and remembered revocations still refuse the rolled-back state. After
restoring, the client shows the device list and asks the user to revoke
anything they do not recognise. If the personal vault itself is gone, the
recovery set is gone too, and recovery is not possible. That is true today.

**Test.** From an empty local store, with the identity space deleted on the
PDS: recover with a software passkey, assert the space is recreated with the
same records and a higher head, and check that another member's client
accepts it. A second run serves an older snapshot to a client that has a
marker, and asserts that it refuses.

## B7. Migration and cutover (review point 4)

Root agreement alone cannot prove that two record sets are equally complete
or fresh, so migration has one authoritative switch, a durable state and a
rule that stops fallback.

**Durable state.** An `identityMigration` record in the personal vault,
signed by a device of the account: `state` ∈ {`copying`, `dual`, `switched`},
the digest of the public set when copying started, and timestamps. Every
step is idempotent. Any full device resumes from the recorded state after an
interruption.

**Steps, driven by the account's own clients (`dern account
migrate-identity`, run automatically on start):**

1. `copying`: create the identity space, copy every public record verbatim,
   reconcile grants (B3), write head 1.
2. `dual`: for one release, every identity change by a new client is written
   to both places, head first. A device change made concurrently by an old
   client lands only in the public repo, so each sync in `dual` diffs the two
   sets and copies any public-only record into the space (never the other
   way).
3. `switched`: after the dual release, re-diff and copy once more. Then
   write a head with `migrated: true` and delete the public records. The
   command lists the `_dern` TXT record for the user to remove (B8).

**Source selection by readers:**

| What the reader finds | Rule |
| --- | --- |
| Identity space with a valid head | Authoritative. Any public records must be a subset of it (by record digest); if not, refuse and warn, because records are missing or the host is meddling. |
| Identity space unreadable (no grant yet) | Treat the account as unverifiable (B3). Never fall back to public records. |
| No identity space (NotFound), no marker | Legacy: verify from public records until the cutover release. |
| No identity space, but this device has an identity-head marker | Refuse. A host that hides the space to force a downgrade is refused. |
| A head with `migrated: true` was ever seen | Never read public records for that account again. |

**Cutover.** Release N ships reading, copying and `dual`. Release N+1 does
`switched` and makes public fallback a hard refusal for every account,
whatever its state. Mixed versions: clients older than N read public records
only and stop verifying a switched account, so N+1 says so in its release
notes, and N warns when a contact's client is older (from the
`identityMigration` state the account exposes in its head).

**Accounts that miss the window.** An account that never ran N and starts on
N+1 migrates itself first (its own keys suffice; no one else is needed).
Until it does, other N+1 clients see it as unverifiable with "Bob has not
moved his identity yet", and refuse rather than read public records.

## B8. Account lifecycle (review point 6)

- **OAuth.** The scope gains
  `space:academy.rawkode.dern.identity?...` with the identity collections and
  `identityHead`, and `space:academy.rawkode.dern.invitation?...` with the
  invitation collections, each with explicit `collection=` and
  `manage=create/update/delete`. Existing installs need `dern login` once;
  the client detects the missing scope and asks, as with the introduction
  scope.
- **Purge.** `collect_purge_inventory` adds the identity space, every
  invitation space the account hosts, the `identitySnapshot` and
  `identityMigration` records, and the local identity-head markers. Purge
  deletes the identity space last, so a purge interrupted mid-way still
  leaves a verifiable account.
- **Reinitialisation after purge.** `dern init` creates a new identity space
  with a new root. Former contacts see a different root and must confirm
  again (`RootKeyChanged` as today).
- **DNS.** Dern only resolves `_dern` TXT records; it cannot delete them.
  Migration prints the exact record to remove, then re-resolves it on each
  start and warns until it is gone.

## Decisions

| Question | Decision |
| --- | --- |
| Fixed space key per account? | Yes, `self`, derivable from the DID. |
| Verifier | `verified_account` / `VerifiedAccount::verify` with pins and remembered revocations, plus the identity-head marker. Not `verify_chain`. |
| Who grants | Each account grants its own space, reconciled from vault membership, contacts and pending invitations. |
| How non-authority roots are trusted | Anchors in the authority-signed membership entry (protocol change). |
| Contacts and the account index | Stay encrypted in the personal vault. No team directory. |
| Migration window | One dual-write release (N), then a hard switch in N+1. New accounts never write public records. |
| Opt-in discoverability | Possible later (`--public`); not built until asked for. |

## Testing

Devnet acceptance tests, each asserted explicitly:

- After `dern init`, pairing, sharing with a reader and a writer, and a
  revocation, the public `describeRepo` and `sync.getRepo` list no
  `academy.rawkode.dern.*` collection. The devnet test's current
  expectation of public records is replaced.
- A firehose subscriber running the same steps sees no
  `academy.rawkode.dern.*` commit for the account.
- No `_dern.<handle>` TXT record is created and the DID document is
  unchanged.
- Three accounts: a reader verifies a writer's items through grants and
  anchors, with no write access to any space (B3).
- OAuth: an install with the old scope is asked to `dern login`, and works
  afterwards.
- Purge then `dern init`: the identity space, invitation spaces and markers
  are gone; the new root is refused by a former contact until confirmed.
- Grant denial and removal: a declined invitation, an expired one, and
  removing the last shared vault each remove the grant; the removed account
  then cannot read the identity space.
- Interrupted migration: kill the client after `copying` and during `dual`,
  restart it, and assert it resumes and converges; a concurrent device add by
  an old client in `dual` is copied.
- Recovery from an empty store with the identity space absent (B6).

Scenario tests in `engine/tests.rs` against a malicious network:

- A host that withholds a revocation still cannot get a revoked device's
  write accepted by a reader that saw it.
- A host that serves an identity head older than the reader's marker, or a
  forked head, is refused.
- A host that hides the identity space of a migrated account to force the
  public records is refused.
- A host that substitutes a non-authority member's root is refused by the
  anchor check.
- A reader without a grant refuses rather than falling back.

Quint: `specs/certs.qnt` models the identity space with its head as the
single source and a host that withholds or rolls it back;
`specs/membership.qnt` adds anchors. Each keeps its must-fail check failing.
Fuzz targets for the new records (`identityHead`, `identitySnapshot`,
invitation records).

## Open questions for sign-off

1. Anchors in membership entries change the membership log format. Is a
   vault-scoped pin acceptable, or should every member confirm every other
   member directly (more short codes, no transitive trust)?
2. Is a 7-day default invitation expiry right?
3. Does one dual-write release give long enough for your own devices and
   teammates to update?

## Next step

Sign-off on this revision, or changes to it. Code starts only after that.
