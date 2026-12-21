// -*- mode: Bluespec; -*-
/**
 * Dern identity spaces (`dern_core::identity::check` and
 * `PinStore::commit_identity`) against a PDS that serves any prefix of the
 * owner's head chain, withholds records, and forges heads with a stolen
 * device key.
 *
 * Models:
 *  - the owner appending heads, each signed by an honest full device, some
 *    of which revoke the stolen device;
 *  - the attacker serving the owner's chain cut short at any head, or cut
 *    short with one head of its own on top, signed by the stolen device and
 *    leaving the revocation out;
 *  - a reader that has pinned the account, keeps a marker (the newest head
 *    it accepted) and the revocations it has seen, and commits both with
 *    each accepted head.
 *
 * A forged head before the reader has seen the revocation is accepted: no
 * check can tell it from the owner's until then. What the model checks is
 * that the window closes for good once the reader has seen the revocation,
 * and that the reader never goes back.
 *
 * Run:
 *   quint run specs/identity.qnt --main=identity --invariant=safety --max-steps=12
 */
module identitySpec {
  // Whether the reader keeps a marker and remembered revocations, as Dern
  // does for a pinned account.
  const MARKER: bool

  pure val DEVICES = Set("laptop", "phone", "stolen")
  pure val HONEST = Set("laptop", "phone")
  pure val MAX_HEADS = 4

  type Head = { seq: int, forged: bool, revoked: Set[str], signer: str }

  // The owner's chain; heads are numbered from 1.
  var owner: List[Head]
  // The newest head the reader accepted, and the one before it.
  var accepted: Head
  var prevSeq: int
  // The reader's marker: position and whether that head was the attacker's.
  var marker: int
  var markerForged: bool
  var remembered: Set[str]
  // Whether the reader has accepted an owner head revoking the stolen device.
  var sawRevocation: bool

  pure val GENESIS: Head = { seq: 1, forged: false, revoked: Set(), signer: "laptop" }

  action init = all {
    owner' = [GENESIS],
    accepted' = GENESIS,
    prevSeq' = 1,
    marker' = 1,
    markerForged' = false,
    remembered' = Set(),
    sawRevocation' = false,
  }

  action unchangedReader = all {
    accepted' = accepted,
    prevSeq' = prevSeq,
    marker' = marker,
    markerForged' = markerForged,
    remembered' = remembered,
    sawRevocation' = sawRevocation,
  }

  action ownerAppends = all {
    owner.length() < MAX_HEADS,
    nondet revoke = Set(Set(), Set("stolen")).oneOf()
    nondet signer = HONEST.oneOf()
    owner' = owner.append({
      seq: owner.length() + 1,
      forged: false,
      revoked: owner[owner.length() - 1].revoked.union(revoke),
      signer: signer,
    }),
    unchangedReader,
  }

  // `check`: the chain runs from the marker to `newest`, through the head
  // the marker names, and `newest` is signed by a device that counts.
  pure def accepts(
    newest: Head,
    markerHeadIsOwners: bool,
    mk: int,
    mkForged: bool,
    rem: Set[str],
  ): bool = and {
    not(MARKER) or newest.seq >= mk,
    not(MARKER) or newest.seq != mk or newest.forged == mkForged,
    not(MARKER) or newest.seq == mk or markerHeadIsOwners != mkForged,
    DEVICES.contains(newest.signer),
    not(newest.revoked.union(if (MARKER) rem else Set()).contains(newest.signer)),
  }

  action read(newest: Head, markerHeadIsOwners: bool): bool =
    if (accepts(newest, markerHeadIsOwners, marker, markerForged, remembered)) all {
      accepted' = newest,
      prevSeq' = accepted.seq,
      marker' = newest.seq,
      markerForged' = newest.forged,
      remembered' = if (MARKER) remembered.union(newest.revoked) else Set(),
      sawRevocation' = or {
        sawRevocation,
        not(newest.forged) and newest.revoked.contains("stolen"),
      },
    } else unchangedReader

  // The owner's chain cut short at head `k`.
  action readOwnersPrefix = all {
    nondet k = 1.to(owner.length()).oneOf()
    // Every head up to `k` is the owner's, so the marker head is too when
    // the marker is at or below `k`.
    read(owner[k - 1], true),
    owner' = owner,
  }

  // The owner's chain up to head `k - 1`, then a head of the attacker's at
  // `k`, signed by the stolen device, that revokes nothing.
  action readForged = all {
    nondet k = 2.to(owner.length() + 1).oneOf()
    read({ seq: k, forged: true, revoked: Set(), signer: "stolen" }, true),
    owner' = owner,
  }

  action step = any {
    ownerAppends,
    readOwnersPrefix,
    readForged,
  }

  // The reader never goes back to an older head.
  val noRollback = accepted.seq >= prevSeq

  // Once the reader has seen the stolen device revoked, it accepts only the
  // owner's heads.
  val noForgeryAfterRevocation = sawRevocation implies not(accepted.forged)

  val safety = and {
    noRollback,
    noForgeryAfterRevocation,
  }
}

// Dern as built.
module identity {
  import identitySpec(MARKER = true).*

  // Expected to FAIL: the reader does see the stolen device revoked.
  val witnessNoRevocationSeen = not(sawRevocation)

  // Expected to FAIL: before the revocation reaches the reader, a forged
  // head is accepted, so the attacker in the model is real.
  val witnessNoForgedAccepted = not(accepted.forged)
}

// Expected to FAIL: a reader without the marker and remembered revocations
// can be served an older head, or the chain cut short before the revocation
// with a forged head on top.
module identityWithoutMarker {
  import identitySpec(MARKER = false).*
}
