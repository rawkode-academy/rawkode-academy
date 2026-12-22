# Formal models

[Quint](https://quint-lang.org) models of the parts of Dern where a design
mistake would be a security bug and where interleavings are easy to get
wrong. Each models the Rust code it names, plus an attacker.

| Spec | Models | Safety properties |
| --- | --- | --- |
| `membership.qnt` | `membership`, 4-step non-atomic `rotation` FSM (`RevokingAccess -> WrappingKeys -> Reencrypting -> Activating`), crash/resume, racing writers during `Reencrypt`, `Engine::share`/`unshare`/`sweep`, and `view` post-expiry checks | the authority stays owner; nobody outside a vault holds its current key; every accepted write comes from a current non-expired writer; a sweep leaves no grant expired at sweep time; pre-Activate re-sync preserves racing writer updates; persisted rotation plans stay consistent |
| `membershiplog.qnt` | `MembershipLog::verify` for both fresh (`seen = None`) and returning (`seen = Some(...)`) devices, failed post-revocation vault rotations, PDS prefix/entry withholding, two devices racing for one create-only `rkey = s<seq>`, and attackers forging entries anywhere with ground digests | `noForkAccepted`: a fresh device never follows a branch the authority did not write; `seenNeverRollsBack`: a returning device's accepted head never regresses or switches branches; `freshDeviceSeesHead`: a fresh device sees the authority's latest entry when served and anchored; `returningDeviceSurvivesFailedRotation`: `seen` keeps working until an active device rotates; `ownWritesNeverRollBack`: with every entry served, no write by the authority's own devices makes a returning device refuse the log |
| `leftbehind.qnt` | items saved under the old key while a rotation publishes the new one, and `Engine::restore_left_behind`, with writers who save from a stale sync, never come back, or lose write access | `nothingLeftBehind`: once a writer has opened the vault, no newer save is missing from it unless the item was edited since; `forgeriesStayOut`: nothing a member saves after losing write access reaches the current epoch |
| `pairing.qnt` | `pairing` sponsor/joiner FSMs with `Certifier::Root` and `Certifier::Device` chains, XChaCha20-Poly1305 AEAD wire messages under `PairingSecret`, dual-side SAS approval (`AwaitingApproval`) over a code that covers the sponsor's root and a joiner nonce committed to before the sponsor's challenge, `expected_did`, authenticated `Reject`, and a network attacker who may hold a leaked ticket | the sponsor shows a code only for the joiner nonce its hello committed to; only sponsor-approved keys are certified; sponsor only approves the joiner's keys; joiner enrols only after joiner-side approval, only for `expected_did` and its own keys, and pins only the account's root; no account secrets cross the wire (verified directly on wire payloads); unauthenticated `Reject`s are ignored |
| `certs.qnt` | `VerifiedAccount::verify` with ordered certificate lists (first-valid-wins on duplicate `device_id`), `RootRotationRecord` transitions, PDS revocation withholding + local `remembered`, offline `verify_chain` (`revocations = []`) vs `SignedCrl`, and stolen devices | a revoked or remembered device never counts; once every stolen device's revocation is observed or remembered no attacker key counts; honest un-stolen devices keep counting; forged `RootRotationRecord`s never hijack the pinned root; `verify_chain` rejects conflicting duplicate certificates and CRL-revoked devices |
| `identity.qnt` | `identity::check` and `PinStore::commit_identity`: an owner's chain of signed identity heads, some revoking a stolen device; a PDS that serves the chain cut short at any head, or cut short with a head signed by the stolen key that leaves the revocation out; a pinned reader's marker and remembered revocations | `noRollback`: the reader never accepts an older head than one it accepted; `noForgeryAfterRevocation`: once the reader has seen the stolen device revoked, it accepts only the owner's heads |
| `rollback.qnt` | `view::build` freshness rules, multi-item `item_id` vs `name` shadowing (owner precedence), offline cache fallback (`cachedSnapshot`), and machine bundle `ReplayGuard` `(epoch, issued_at, digest)` monotonicity, rationed epoch advance and floor lapse | item high-water marks only move forward (online and offline); accepted records exist; non-owner writers cannot shadow owner-authored items of the same name; `ReplayGuard` `(epoch, issued_at, digest)` is monotonic while its floor is live, refuses same-second digest swaps, and advances no further than its allowance |
| `travel.qnt` | `travel` policy (`safe_for_travel`), locking policy mutations while active, `TrustStore::enable_travel_mode_and_purge` atomic purge of excluded local snapshots/views/index/outbox/rotation plans, preserved `item_marks` across purges, and `view::build_scoped` access blocking | `excludedPurged`: excluded vaults retain no local cached snapshots, views, index rows, outbox entries, or rotation plans while active; `excludedReadBlocked`: open/read never returns an excluded vault while active; `highWaterMonotone` and `noStaleAccept`: preserved rollback marks prevent stale PDS replays after disabling Travel Mode |

Each spec also has checks that must fail, so passing runs are not vacuous:
`membershipWithoutDemotionRotation` drops key rotation on demotion and leaves a
demoted writer's writes accepted; `membership` witnesses (`witnessNoRotation`,
`witnessNoCrash`) confirm multi-epoch rotation and crash/resume occur;
`membershipLogAsBefore` is the log rule up to `07d154d` and violates both
log properties; `membershipLog` witnesses (`witnessNoSeenProgress`,
`witnessNoFailedRotation`, `witnessNoStaleWrite`) show `seen` advances, and failed
rotations and refused stale writes occur; `membershipLogOverwriting` lets a later write
replace an entry, as before create-only entries, and a returning device is locked out;
`leftBehindWithoutRestore` leaves such items alone and loses one,
`leftBehindFromAnyone` restores them whoever wrote them and lets a removed
member back in, and `witnessNoRestore` shows a restore happens;
`certsWithoutCascade` drops the cascade and an attacker device outlives its
sponsor's revocation; `noDeepChain`, `witnessVerifyChainBlindWithoutCrl`, and
`witnessNoRootRotation` confirm deep vouch chains, offline blindness without a
CRL, and root key rotation; `pairingCompletes` (`notEnrolled`,
`notEnrolledViaDeviceChain`) and `pairingLeakyWire` prove pairing completes
across both certifier modes and `noAccountKeysOnWire` is non-vacuous;
`pairingWithoutRootBinding` leaves the root out of the code and a ticket
holder gets the joiner to pin its own root; `pairingWithoutCommitment` skips
the commitment check and the joiner side picks its nonce after the sponsor's;
`identityWithoutMarker` drops the marker and remembered revocations, so an older head or a forged one after the revocation is accepted; `identity` witnesses (`witnessNoRevocationSeen`, `witnessNoForgedAccepted`) show the revocation is seen and that a forged head is accepted before it, so the attacker is real; `witnessNoProgress` and `witnessBundleNoProgress` confirm vault items, offline
caches, and machine bundle guards advance; `witnessBundleNoLapse` confirms a
lapsed bundle epoch floor can be lowered; and `travelWithoutPurge`,
`travelWithMutablePolicy`, `witnessNoPurge`, `witnessNoBlockedRead`, and
`witnessNoResyncRollbackGuard` confirm Travel Mode purges excluded vaults,
locks policy changes while active, blocks excluded reads, and preserves
rollback marks.

```sh
npm i -g @informalsystems/quint
scripts/quint.sh              # simulation, 10k traces per property
scripts/quint.sh --verify     # simulation + bounded model checking (needs Java)
QUINT_MODE=verify scripts/quint.sh   # bounded model checking only
```

Everything else (parsers, crypto round-trips, the item chain rules, the
CLI's input handling) is covered by property tests (`proptest`) and fuzz
targets (`fuzz/`).
