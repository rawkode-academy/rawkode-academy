# Design: keep identity records out of the public repo

Status: the privacy requirement is approved. Option B below is the
recommended architecture. This revision answers the re-review of b12d20a
(recovery bootstrap, validating before committing trusted state, public
fallback and cutover, the revocation gate for item writes, introductions,
contact grants, head signatures and space references). It needs sign-off
before any code is written. Tracks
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
duplicated, so public-repo verification in release N uses the same
check-then-commit order.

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

**Removing** a grant needs positive evidence, never an absence:

- the DID was removed from a vault in an authority-signed membership entry,
  or a contact tombstone for it exists in the personal vault, or an
  invitation to it was declined, cancelled or expired (B4); and
- in this sync, the personal vault's contact list and the snapshot of every
  vault in the account's vault index were all read fresh, and none of them
  names the DID.

If any source could not be read, reconciliation only adds. A grant with no
evidence either way (for example, one left by an older client) is kept and
listed by `dern identity grants`, where the user can remove it by hand. An
incomplete inventory can therefore leave a grant in place for longer, but it
can never remove one that is still needed.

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

**First anchors for existing logs.** Existing entries have no anchors. When
the authority's client first runs a release with anchors:

1. It waits until it can verify every member through their identity spaces
   (members grant it on their own next sync, since it is in every one of
   their vaults).
2. For each member it has pinned, it uses the pinned root. For each member it
   has verified but not pinned, it asks the owner to confirm them (short code
   or fingerprint) first.
3. It writes one `anchors` entry, signed like any membership entry, naming
   every confirmed member. Members not yet confirmed are left out.

Until a member has an anchor, other members treat its root exactly as today
(verified, not pinned) and record it in their identity-head marker. When the
anchor arrives it must match that root or a verified rotation of it, or the
member is refused. So the upgrade never accepts less than today, and anchors
only add authentication.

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
through only once every grant is in place. Add a legacy-log case: a vault
created before anchors gets its first `anchors` entry, and a host that
substitutes Carol's root before or after it is refused. The devnet test does
the same with real grants.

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
the other account (B3 evidence: a `reject` or a timeout).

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
| Declined | Bob writes `invitationDecline`; Alice's next sync deletes the offer and counts it as removal evidence (B3). |
| Cancelled | Alice deletes the offer; her sync counts it as removal evidence. |
| Expired | Offers expire after 7 days. Alice's sync deletes them; Bob ignores an expired offer even if it is still served. |
| Accepted | Alice deletes the offer after admission. |
| Bob leaves or is removed from the last shared vault | Grant removed under B3's evidence rule, unless he is still a confirmed contact. |
| Contact removed | A contact tombstone in the personal vault is the evidence; the grant goes unless a shared vault still names him. |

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

Then the set's signature is checked against that root, as today. Existing
recovery sets already have the root in their AEAD context, so they need only
the hint, which the account's clients write during migration step 1 (B7)
while the root is still verifiable from the public records. No envelope is
re-sealed.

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

## B7. Migration and cutover (review point 3)

**No decision depends on why a read failed.** A spaces read can return
`SpaceNotFound` when access is denied
([`authorizeSpaceSync`](https://github.com/bluesky-social/atproto/blob/main/lexicons/com/atproto/space/authorizeSpaceSync.json)),
so NotFound, a missing grant, a refusal and a network error are all treated
as one outcome: "identity space unavailable". Whether public records may be
used is decided by the client's release and the reader's own durable state,
never by the error.

**Why release N can read public records safely.** In release N every client
of a migrating account writes each identity change to the public repo first
and then to the space. Older clients write only to the public repo. So during
N the public set is always complete, and the space is a subset of it. N
readers therefore verify from the public records, as today, and use the space
as a cross-check.

**Reader rules.**

| Reader | Rule |
| --- | --- |
| Release N, no marker with `migrated: true` for the account | Verify from public records, as today. If the space is readable and has a head, its covered records must be a subset of the public set (by digest); if not, refuse and warn. Record the head marker. |
| Release N, has seen a head with `migrated: true` | Space only. Never read public records for that account again. |
| Release N+1 and later | Space only, for every account. Unavailable means unverifiable, never public. |

The `migrated: true` marker is stored with the head marker, so this
eligibility is durable on each device.

**Writer state.** An `identityMigration` record in the personal vault,
signed like a head: `state` ∈ {`copying`, `dual`, `switched`}, the digest of
the public set at the last copy, and timestamps. Every step is idempotent.
Any full device resumes from the recorded state.

1. `copying` (release N): write the recovery root hints (B6), create the
   space, copy every public record verbatim, reconcile grants, write head 1.
   Interrupted here: the space has no head or a partial one, and N readers
   still use the public set.
2. `dual` (release N): each change goes public first, then space. On every
   sync, diff the two and copy any public-only record (from an older client,
   or a change interrupted between the two writes) into the space. Never copy
   the other way.
3. `switched` (release N+1): re-diff, copy, then write a head with `migrated:
   true`, and only then delete the public records. The command lists the
   `_dern` TXT record to remove (B8). Interrupted after the head: the next
   start finishes the deletion.

**Old clients after the switch.** An older client of the same account that
writes a device or revocation to the public repo after `switched` is not read
by anyone on N+1. The account's N+1 clients look for `academy.rawkode.dern.*`
records in the public repo on every sync; any they find are verified, copied
into the space under a new head, deleted publicly, and the user is told which
device needs updating. Other accounts' clients older than N+1 stop verifying
a switched account once its public records are gone, which fails closed.

**Residual risk, stated.** After the switch, a host could replay deleted
public records to a reader still on N that never saw the account's
`migrated` head. That reader is exposed to stale records, which is the same
exposure it has today to a host that withholds public revocations. Upgrading
to N+1 removes it.

**Accounts that miss the window.** An account that never ran N and starts on
N+1 migrates itself first; its own keys are enough. Until then other N+1
clients see it as unverifiable with "Bob has not moved his identity yet".

**Dual-write length.** The one-release window is a proposal only, deferred
until the mixed-client and interruption tests below pass.

## B8. Account lifecycle

- **OAuth.** The scope gains `space:academy.rawkode.dern.identity?...` and
  `space:academy.rawkode.dern.invitation?...` with explicit `collection=` for
  every record kind above and `manage=create/update/delete`. Existing installs
  need `dern login` once; the client detects the missing scope and asks, as
  with the introduction scope.
- **Purge.** `collect_purge_inventory` adds the identity space, every
  invitation space the account hosts, the `identitySnapshot`,
  `identityMigration` and `recoveryRoot` records, and the local markers.
  Purge deletes the identity space last, so a purge interrupted mid-way still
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
| Space key | `literal:self`, one identity space per account, address derivable from the DID. |
| Verifier | `VerifiedAccount::verify` with pins and remembered revocations, plus the head chain and marker, as a pure check before one atomic commit. Not `verify_chain`. |
| Head signers | A full device that counts, with its vouching chain, or the root during set-up and recovery. |
| Who grants | Each account grants its own space; adds from any source, removes only on evidence after a complete read. |
| Non-authority roots | Anchors in authority-signed membership entries (protocol change), with a first `anchors` entry for existing logs. |
| Writes with an unverifiable member | Refused, item writes included, as today. |
| Recovery bootstrap | Unsigned root hint beside each recovery set, accepted only when a passkey slot opens under it and the recovered keys derive it. |
| Public fallback | Release N reads public records (complete under dual-write) unless a migrated head was seen; N+1 never does. Never decided from an error code. |
| Contacts and the account index | Stay encrypted in the personal vault. No team directory. |
| Opt-in discoverability | Possible later (`--public`); not built until asked for. |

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
- Three accounts, including a legacy vault getting its first anchors (B3).
- A short-code introduction between two migrated accounts, with the
  identity grants made and, on failure, removed (B4).
- OAuth: an install with the old scope is asked to `dern login`, and works
  afterwards.
- Purge then `dern init`: the identity space, invitation spaces, hints and
  markers are gone; the new root is refused by a former contact until
  confirmed.
- Grants: a declined, a cancelled and an expired invitation, removal from the
  last shared vault and a contact removal each remove the grant; an
  unreadable vault during the same sync keeps it.
- Mixed clients and interruption: kill the client during `copying`, during
  `dual` between the public and space writes, and after the `migrated` head
  but before the public deletion; restart and assert it converges. An old
  client adds a device during `dual` and after `switched`; both are copied.
  An N reader and an N+1 reader verify the same account at each step.
- Recovery from an empty store with the identity space absent (B6).

Scenario tests in `engine/tests.rs` against a malicious network:

- A host that withholds a revocation still cannot get a revoked device's
  write accepted by a reader that saw it.
- A head chain with a gap, a fork or a lower `seq` than the marker is
  refused, and the pin, revocations, cache and marker are unchanged
  afterwards.
- A host that returns `SpaceNotFound` for a migrated account is refused, not
  answered from public records.
- A host that substitutes a member's root before or after its first anchor is
  refused.
- An item write with a member whose identity is unavailable is refused.
- A swapped recovery root hint fails to open any slot.

Quint: `specs/certs.qnt` models the identity space with its head chain as the
single source and a host that withholds, forks or rolls it back;
`specs/membership.qnt` adds anchors and the first-anchor step. Each keeps its
must-fail check failing. Fuzz targets for the new records (`identityHead`,
`identitySnapshot`, `recoveryRoot`, invitation records).

## Open questions for sign-off

1. Is a vault-scoped pin through anchors acceptable, or should every member
   confirm every other member directly (more short codes, no transitive
   trust)?
2. Should `dern identity grants` also offer to remove grants with no evidence
   automatically after a long quiet period, or stay manual?
3. After the tests above pass, how long should `dual` run?

## Next step

Sign-off on this revision, or changes to it. Code starts only after that.
