# Design: keep identity records out of the public repo

Status: approved. Option B is the architecture. David answered the open
questions on 2026-12-21: Dern has no active users, so there is one way to do
each thing and nothing old is kept. There is no migration, no dual-write and
no public fallback; the public records, the `_dern` TXT record and every code
path that reads or writes them are deleted. Tracks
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
The firehose and any archive of it keep them. The cutover (B7) stops future
disclosure only, and the docs say so.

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
`academy.rawkode.dern.identity`, whose lexicon declares `key:
"literal:self"`, so there is exactly one per account. Its own
devices write; other accounts are read-only members. One location per
account, nobody writes into anyone else's space, and readers need no write
access. The rest of this note specifies B.


## B1. What the identity space holds

The space is `at:space/<did>/academy.rawkode.dern.identity/self`, derivable
from the DID alone, so nobody needs `listSpaces` to find it. A record in it
is `at:space/<did>/academy.rawkode.dern.identity/self/<did>/<collection>/<rkey>`
([atproto spaces addressing](https://atproto.com/guides/spaces-data)).
Whether the caller may read it is the PDS's permission check.

It holds:

- The four existing record kinds, unchanged: same lexicons, same signatures.
- `academy.rawkode.dern.identityHead` records, one per identity change, with
  rkey `seq` (zero-padded) and written create-only. Each holds `seq`, the
  previous head's digest, a SHA-256 digest over the sorted digests of every
  identity record it covers, and a signature.

**Who signs a head.** The same signers who may change identity today, and
nobody else:

- a full device that counts at that head, which signs with its device key
  and carries its vouching chain, exactly as `vouching_certifier` certifies a
  new device (`Certifier::Device { keys, chain }`); or
- the root key, which a device holds only while it is being set up or
  recovered (`AccountKeys` from `dern init` or from a recovery envelope).

There is no separate "root-signed head". The earlier summary said so and was
wrong; it now matches this section.

**Concurrent writers.** Head rkeys are create-only, so two devices cannot
both publish `seq` n+1. The loser re-reads, re-applies its change on top and
retries. The space transport must expose create-only writes as the public
`Publisher` already does for rotations (`ports.rs`); the devnet test confirms
the PDS refuses a second create at the same rkey before any other code is
written.

**Interrupted publication.** A change writes its identity records first and
its head last. If the client stops between the two, the records are in the
space but no head covers them. Readers ignore uncovered records, with one
exception: an uncovered revocation that verifies is applied, because it can
only reduce trust. The writer finishes the change from its outbox on next
start. Its new head covers what is there.

## B2. Verification and rollback (review points 1 and 2)

The verifier is `Engine::verified_account` / `VerifiedAccount::verify`, not
`cert::verify_chain`, which ignores revocations, rotations and pins and stays
limited to pairing and machines.

**Nothing trusted changes until the whole candidate is valid.** Today
`verified_account` verifies and then calls `set_pinned_root`,
`remember_revocations` and `cache_account` in turn. B splits that into a pure
check and one commit:

1. **Fetch.** Read the identity records and every head from the reader's
   marker `seq` (or from 1 if it has none) to the newest.
2. **Check the head chain.** Each head's `prev` is the digest of the one
   before it, and the first head after the marker has the marker's digest as
   `prev`. A gap, a fork (same `seq`, another digest) or a newest `seq` below
   the marker refuses the account. This is how continuity is shown across any
   number of missed updates.
3. **Check coverage.** Every record the newest head lists is served and
   matches its digest. A missing one refuses the account.
4. **Verify.** Run `VerifiedAccount::verify(did, covered records, pinned,
   remembered)` with no side effects, then check the newest head's signer
   counts in that result (root, or a full device with a valid chain), and
   that each earlier head in the range was signed by the root or by a device
   that appears in the verified records.
5. **Commit, once and atomically.** One new `TrustStore` call,
   `commit_identity(did, IdentityCommit { pin, revocations, head, records })`,
   writes the new pin (only for a verified rotation), the newly seen
   revocations, the head marker and the cache in a single transaction. Turso
   gives the transaction. An error at any step before this leaves every
   trusted value as it was.

The existing `verified_account` side effects are moved into this call, not
duplicated. There is no other verification path.

**Marker.** `identity_head(did) -> Option<(seq, digest)>`, kept for every
account this device has verified, pinned or not, and cleared by purge.
Remembered revocations still apply on top.

## B3. Grants and multi-member vaults

Only a space's owner can add members to it, so every account grants access
to its own identity space. Each of its full devices reconciles on every sync:

> Readers of my identity space = every member of every vault I belong to
> ∪ my confirmed contacts ∪ the recipients of my pending invitations.

**Adding** a grant is idempotent and happens as soon as any source names a
DID.

**Reconciling** is exact, and happens only after a complete read. In a sync
where the personal vault's contact list, its vault index and the snapshot of
every vault in that index were all read fresh, the grant list is set to the
computed set: missing grants are added and every other grant is removed. If
any source could not be read, nothing changes and the sync warns.

A host can only make the computed set smaller by withholding a source, which
removes grants. That fails closed: the affected members cannot verify this
account and refuse its writes (below). It never widens who can read. There is
no manual grant list and no grant kept "just in case".

**Root confirmation through anchors (protocol change).** Today the
membership log maps DID → role and binds no root, so a non-authority
member's root is verified but never pinned.

- A membership entry gains `anchors: DID → root fingerprint`. The authority
  writes the fingerprint it confirmed (`confirm_account`, by short code or
  comparison) when it admits a member. A rotation of a member's root is
  carried forward by the next entry the authority signs after verifying the
  rotation.
- Other members accept a member's root only if it matches that member's
  anchor in the newest accepted entry, or follows from it by a verified
  rotation chain. Trust in the vault's confirmed authority extends to the
  members it vouches for, for that vault only.
- `specs/membership.qnt` gains anchors; its must-fail check gets a variant
  in which the host substitutes a member's root.

**Anchors are required.** Every membership entry that adds a member carries
that member's anchor, and the vault's first entry anchors the authority
itself. A member without an anchor is not a member: its records are left out
of the view and writes are refused until the authority anchors it. There is
no unanchored mode and no backfill, because there are no existing logs to
keep (B7).

Each member trusts other members through the authority's anchors rather than
confirming every other member directly. That is the stronger choice, not the
weaker one: the authority already decides who is a member at all, so direct
member-to-member confirmation would not remove any trust in the authority,
and against the host both are equal (a substituted root fails either check).
Direct confirmation would add one short code per pair of members for no
security gain, and a check people skip is weaker than one they never see.

**Admission.** The authority must verify an invitee before wrapping a key, so
the invitee grants the authority read access when it accepts (B4). After
admission, the new member grants every existing member on its next sync, and
each existing member's device grants the new member on its own.

**Unavailable members and the revocation gate (review point 4).** Current
sync (`sync.rs`, before encrypting another write) verifies every member that
can hold an envelope, including members without a repository in the
snapshot, and refuses on failure. B keeps that rule unchanged for every
write, item writes included:

- A write of any kind (item, key wrap, rotation, membership) needs every
  member that holds an envelope to verify, through its identity space. A
  member whose grant has not arrived blocks writes with "waiting for Bob's
  device to sync", exactly as an unreachable PDS does today.
- Reading follows today's warn path: an author who cannot be verified has
  their records left out of the view with a warning, and nothing falls back
  to unverified data. Reads with `allow_cached` keep today's behaviour.
- Removing a member stays possible while they are unreachable: removal needs
  the authority's signature, not the removed member's identity.

**Test.** Extend the three-account engine test: Alice (owner) adds Carol as
writer, then Bob as reader. Assert that Bob cannot verify Carol until Carol
has synced and granted him; that Carol's item write is refused while Bob's
grant to her is missing; that Bob then verifies Carol's items against the
anchor Alice wrote; and that Carol's rotation and a key rotation by Alice go
through only once every grant is in place. A host that substitutes Carol's
root is refused, and so is a member added without an anchor. The devnet test
does the same with real grants.

## B4. Invitations and introductions

**The introduction this builds on.** The teammate short code
([contact-verification.md](../contact-verification.md), merged) runs in a
space of type `academy.rawkode.dern.introduction` on the PDS of the account
whose DID sorts first (the host). Its space key is `HKDF(sorted DIDs)`, the
host grants the guest write access, each side writes
`academy.rawkode.dern.introductionMessage` records (`commit`, `nonce`,
`reveal`, `reject`), and the host deletes the space when the exchange ends.
Each side fetches the other's root itself. With B that fetch needs a grant,
so each side grants the other read on its identity space when the exchange
starts, and removes it again if the exchange fails and no other source names
the other account (the next exact reconciliation, B3, drops it).

**Invitations** use a separate space type, because the inviter is not always
the DID that sorts first and a pair can have several invitations open:

1. Alice creates `academy.rawkode.dern.invitation` with space key
   `HKDF("dern/v1/invitation", Alice's DID, Bob's DID)`, one per ordered pair.
   She grants Bob write on it and read on her identity space.
2. Alice writes an `invitationOffer` (rkey: a random invitation id): vault
   reference, role, expiry, her root fingerprint, signed by her device with
   its chain. The vault name is not sent before access.
3. Bob finds it from a `dern://join` link that carries Alice's DID and the
   invitation id (first contact), or by reading the derived space for each of
   his confirmed contacts on sync (later invitations). Neither needs
   `listSpaces`. If a read fails for any reason, Bob treats it as "no
   invitation".
4. Bob accepts by granting Alice read on his identity space and writing an
   `invitationAcceptance` with the invitation id. If either side has not
   pinned the other, the app runs the short-code introduction first.
5. Alice verifies Bob (B2), writes the membership entry with Bob's anchor,
   wraps the key and adds him to the vault space. She then deletes the offer,
   and deletes the space when it holds no live offers.

**Cleanup.**

| Case | What happens |
| --- | --- |
| Declined | Bob writes `invitationDecline`; Alice's next sync deletes the offer, and reconciliation (B3) drops the grant. |
| Cancelled | Alice deletes the offer; reconciliation drops the grant. |
| Expired | Offers expire after 7 days. Alice's sync deletes them; Bob ignores an expired offer even if it is still served. |
| Accepted | Alice deletes the offer after admission. |
| Bob leaves or is removed from the last shared vault | Reconciliation drops the grant unless he is still a confirmed contact. |
| Contact removed | Reconciliation drops the grant unless a shared vault still names him. |

Removing a grant stops future reads. It does not undo what Bob already read,
and the docs say so.

## B5. Revocation freshness

Neither option makes revocation fresh against a host that withholds the
newest records, and this design does not claim so. B gives:

- One place to look, so a client can require that it read an author's
  identity head within a bounded time before accepting a new write from that
  author (a freshness window, policy in `dern-session`).
- The head chain and marker (B2) and remembered revocations stop a host from
  hiding a revocation or a newer head this reader has seen.
- A reader that has never seen a revocation, and whose host withholds it, is
  still exposed, as with the public repo today. Root-bound vouching
  (`DeviceRecord.issuer`, cascade revocation) limits what a revoked device can
  do once any reader sees the revocation.

## B6. Recovery (review point 1)

**What exists today.** A passkey recovery set (`.passkeyRecovery` in the
personal vault) has rkey `b64(sha256(root))` and slots sealed under a key
derived from the PRF result, with `scope`, `handle` and the root public key
in the AEAD context (`recovery_prf.rs`). Opening a slot needs the root public
key, and `recover_with_passkey` gets it from the published records. So the
root has to come from somewhere other than the identity space.

**Bootstrap material: a root hint.** B adds one record next to each recovery
set, `academy.rawkode.dern.recoveryRoot`, same rkey, holding the root public
key in clear. It needs no signature, and any full device may write it,
because nothing about it is trusted on its own. The root it names is accepted
only if all three hold:

1. `sha256(hint) == rkey` of the recovery set it sits beside;
2. a slot opens with the PRF result under a context that contains that root.
   Only someone holding the passkey could have sealed such a slot; a host that
   swaps the hint makes opening fail;
3. the opened `AccountKeys` derive the same root public key.

Then the set's signature is checked against that root, as today. The hint is
written in the same step as the recovery set it belongs to, every time one is
created or extended, so every set has one. A set without a hint cannot be
used for recovery.

**Authenticated identity snapshot.** Each identity change also writes an
`identitySnapshot` into the personal vault: every identity record verbatim,
the newest head and the grant list, sealed like any personal-vault item and
signed like a head (B1): by a full device that counts, with its vouching
chain, or by the root while recovering. A snapshot is valid only if
`VerifiedAccount::verify` accepts its records and its signer counts in them.

**Restoration from an empty local store, with the identity space absent or
unreadable:**

1. Sign in with OAuth; open the personal vault snapshot.
2. Bootstrap the root from the hint and a passkey (above). If the user
   typed or scanned an expected fingerprint, it must match too.
3. Open the recovery set and recover the account keys as today.
4. Verify the newest `identitySnapshot` against the bootstrap root. Its
   current root must equal the bootstrap root; a recovery set left behind by
   a rotation is refused with "recovery set out of date".
5. Recreate the identity space with the snapshot's records unchanged, re-grant
   from its grant list and reconcile (B3).
6. Write head `seq` + 1, signed with the recovered root, chained to the
   snapshot's head, so other readers' markers accept it as an extension.
7. Certify the new device with the recovered root as today.

**Guarantee, stated in the docs.** Restoration brings back the newest
identity state the host still serves in the personal vault. A fresh device
has no marker, so if the host serves an older snapshot, restoration can lose
changes made after it. Other members' markers and remembered revocations
still refuse the rolled-back head (it would reuse a `seq` with another
digest). After restoring, the client shows the device list and asks the user
to revoke anything they do not recognise. If the personal vault itself is
gone, the recovery set is gone too, and recovery is not possible; that is
true today.

**Test.** From an empty local store, with the identity space deleted on the
PDS: recover with a software passkey, assert the space is recreated with the
same records and a higher head, and that another member's client accepts it.
A swapped hint fails to open. An older snapshot served to a client with a
marker is refused.

## B7. Cutover: one way, nothing old kept

Dern has no active users, so there is no migration. One breaking release
(`feat(dern)!`) switches every client at once:

- **Identity is read only from the identity space.** Any failed read (a
  missing space, `SpaceNotFound`, which the PDS also returns when access is
  denied, a refusal or a network error) means the account is unverifiable.
  The client never asks why a read failed, and there is no public fallback,
  so the error code decides nothing
  ([`authorizeSpaceSync`](https://github.com/bluesky-social/atproto/blob/main/lexicons/com/atproto/space/authorizeSpaceSync.json)).
- **Identity is written only to the identity space.** `Publisher`'s
  public-repo writes for the four record kinds are deleted, as is reading
  them in `Network::account_records`.
- **DNS anchors are deleted.** Dern stops resolving `_dern.<handle>` TXT
  records and the docs stop telling people to publish one. A root is
  confirmed by the short code or the fingerprint in a `dern://join` link,
  which are the two ways that remain (contact-verification.md and README are
  updated in the same release).
- **Old records are not migrated.** Existing test accounts run `dern purge`
  and `dern init` again. Purge already deletes the public records; the
  release notes list the `_dern` TXT record for anyone who set one, since
  Dern cannot delete DNS.
- **Old clients stop working.** A client from before the release finds no
  public records and fails closed. Nothing on the new side reads or writes
  what it expects.
- **Recovery sets are created with their hint** (B6) from the start; there
  are no older sets to backfill.
- **Membership logs start with anchors** (B3); there are no older logs.

The lexicons keep the four record kinds (they now live in the space), and the
`identityHead`, `identitySnapshot`, `recoveryRoot` and invitation lexicons are
added. Nothing named for migration (`identityMigration`, `migrated`, release
N or N+1 rules) exists.

## B8. Account lifecycle

- **OAuth.** The scope gains `space:academy.rawkode.dern.identity?...` and
  `space:academy.rawkode.dern.invitation?...` with explicit `collection=` for
  every record kind above and `manage=create/update/delete`. Existing installs
  need `dern login` once; the client detects the missing scope and asks, as
  with the introduction scope.
- **Purge.** `collect_purge_inventory` adds the identity space, every
  invitation space the account hosts, the `identitySnapshot` and
  `recoveryRoot` records, and the local markers. It keeps deleting any
  `academy.rawkode.dern.*` records left in the public repo, so a test account
  from before the cutover can be cleaned up.
  Purge deletes the identity space last, so a purge interrupted mid-way still
  leaves a verifiable account.
- **Reinitialisation after purge.** `dern init` creates a new identity space
  with a new root. Former contacts see a different root and must confirm
  again (`RootKeyChanged` as today).
- **DNS.** None. Dern no longer reads or writes `_dern` TXT records (B7).

## Decisions

| Question | Decision |
| --- | --- |
| Space key | `literal:self`, one identity space per account, address derivable from the DID. |
| Verifier | `VerifiedAccount::verify` with pins and remembered revocations, plus the head chain and marker, as a pure check before one atomic commit. Not `verify_chain`. |
| Head signers | A full device that counts, with its vouching chain, or the root during set-up and recovery. |
| Grants | Each account grants its own space. Exact reconciliation after a complete fresh read; no change otherwise. No manual list. |
| Non-authority roots | Anchors in authority-signed membership entries, required for every member. No direct member-to-member confirmation. |
| Writes with an unverifiable member | Refused, item writes included, as today. |
| Recovery bootstrap | Unsigned root hint written with each recovery set, accepted only when a passkey slot opens under it and the recovered keys derive it. |
| Public records and DNS | Deleted. No dual-write, no fallback, no migration; test accounts purge and re-init. |
| Contacts and the account index | Stay encrypted in the personal vault. No team directory. |
| Opt-in discoverability | Not built. |

## Testing

Devnet acceptance tests, each asserted explicitly:

- After `dern init`, pairing, sharing with a reader and a writer, and a
  revocation, the public `describeRepo` and `sync.getRepo` list no
  `academy.rawkode.dern.*` collection. The devnet test's current expectation
  of public records is replaced.
- A firehose subscriber running the same steps sees no
  `academy.rawkode.dern.*` commit for the account.
- No `_dern.<handle>` TXT record is created and the DID document is
  unchanged.
- A second create at an existing head rkey is refused by the PDS (B1).
- Three accounts with anchors and grants (B3).
- A short-code introduction between two accounts, with the
  identity grants made and, on failure, removed (B4).
- OAuth: an install with the old scope is asked to `dern login`, and works
  afterwards.
- Purge then `dern init`: the identity space, invitation spaces, hints and
  markers are gone; the new root is refused by a former contact until
  confirmed.
- Grants: a declined, a cancelled and an expired invitation, removal from the
  last shared vault and a contact removal each remove the grant; a stray
  grant added by hand on the PDS is removed; an unreadable vault in the same
  sync changes nothing.
- Interrupted publication: kill the client between an identity record and
  its head; restart and assert the head is written and readers converge.
- A pre-cutover account: its public records and `_dern` TXT record are never
  read, and `dern purge` deletes its public records.
- Recovery from an empty store with the identity space absent (B6).

Scenario tests in `engine/tests.rs` against a malicious network:

- A host that withholds a revocation still cannot get a revoked device's
  write accepted by a reader that saw it.
- A head chain with a gap, a fork or a lower `seq` than the marker is
  refused, and the pin, revocations, cache and marker are unchanged
  afterwards.
- A host that returns `SpaceNotFound` (or any error) for the identity space
  gets the account refused, even with valid public records present.
- A host that substitutes a member's root is refused by the anchor check, and
  a member without an anchor is refused.
- An item write with a member whose identity is unavailable is refused.
- A swapped recovery root hint fails to open any slot.

Quint: `specs/certs.qnt` models the identity space with its head chain as the
single source and a host that withholds, forks or rolls it back;
`specs/membership.qnt` adds required anchors. Each keeps its
must-fail check failing. Fuzz targets for the new records (`identityHead`,
`identitySnapshot`, `recoveryRoot`, invitation records).

## Next step

Implementation, one pull request per step, each with its tests: the identity
space and head chain with `commit_identity`; anchors; grants and
invitations; recovery hint and restoration; deleting the public and DNS
paths.

## As built (first step)

The first pull request builds B1, B2, the grants of B3 without anchors, B7
and the purge and scope of B8, and deletes the public records and DNS anchors
in the same release. Where it differs from the sections above:

- **Only a full device signs a head.** The root never does. `dern init`
  certifies the first device and that device signs the first head; recovery
  certifies the new device under the recovered root and the new device signs.
  Every change the root makes (a rotation, a recovery) also re-certifies a
  device that counts, so a head always has a signer. Readers refuse a head
  signed by a machine or by a device that does not count.
- **Record keys are content-addressed.** A record's key is a prefix (`r`
  root, `o` rotation, `d` device, `x` revocation) and the digest of the
  record, written once and never replaced. A rotation therefore never
  overwrites the root a reader is still checking, and a record a head lists
  is found by its key. The head (`h<seq>`, twelve digits) lists the record
  digests themselves, sorted, not a digest over them.
- **Markers only for pinned accounts.** A marker kept for an account the
  device has not pinned would let a host that serves a forged identity on
  first contact leave a marker that refuses the genuine identity later.
  `identity::check` ignores the marker unless the account is pinned, and
  `IdentityCommit::head` is `None` for an unpinned one.
- **Members who have not opened the vault yet.** A member is granted read
  access to the others' identities when they sync the vault. Until a member
  has done so, the others cannot read their identity: a write then goes ahead
  with a warning that names them. A member whose identity this device has
  read before and that is now unreadable stops writes, as any unverifiable
  member did before, since that is how a host would hide a revocation.
- **Publishing is retried, not queued.** A writer that loses the race for a
  head re-reads and retries up to five times. A change interrupted between
  its records and its head is finished by the next change, whose head covers
  what is there; a valid uncovered revocation is applied meanwhile.
- **The public repo scope is delete-only.** OAuth asks for
  `repo:<collection>?action=delete` for the four old collections, so purge
  can still delete what an older client left there. Nothing writes there.
- **Confirmation needs both sides.** Reading an account's identity needs
  their grant. `confirm_account` and `introduction_peers` grant first, so
  `dern contacts verify` works when both run it, and a one-sided
  confirmation fails with a message saying what the other side must do.

Anchors in membership entries (B3), invitation spaces (B4), the recovery hint
and snapshot (B6) and exact reader reconciliation from the clients follow in
their own pull requests.
