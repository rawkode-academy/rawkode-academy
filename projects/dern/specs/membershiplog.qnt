// -*- mode: Bluespec; -*-
/**
 * Dern's membership log (`dern_core::membership::MembershipLog::verify`)
 * against a malicious PDS and racing writers.
 *
 * Models both fresh devices (`seen = None`) and returning devices (`seen = Some`),
 * failed post-revocation vault rotations (leaving the log head signed by a
 * revoked device until an active device chains over it), PDS prefix/entry
 * withholding (`pdsServed`), and `laptop` and `phone` racing for the same
 * `rkey = s<seq>` in Alice's repo. The key is written create-only, so the
 * loser's entry is refused; before that it replaced the winner's.
 *
 * Run:
 *   quint run specs/membershiplog.qnt --main=membershipLog --invariant=safety --max-steps=10 --max-samples=20000
 *   quint verify specs/membershiplog.qnt --main=membershipLog --invariant=safety --max-steps=8
 */
module membershipLogSpec {
  // true: the rule as built now. false: the rule up to 07d154d.
  const HARDENED: bool
  // true: entries are create-only. false: a later write replaces the entry.
  const CREATE_ONLY: bool

  pure val AUTHORITY = "alice"
  pure val ACCOUNT_OF = Map("laptop" -> "alice", "phone" -> "alice", "bobdev" -> "bob")
  pure val DIGESTS = 0.to(3)
  pure val MAX_ENTRIES = 6
  pure val NONE = -1

  type Entry = {
    seq: int,
    parent: int,
    device: str,
    owners: Set[str],
    digest: int,
    // Ids from entry 0 to this entry, inclusive.
    path: List[int],
  }

  var entries: int -> Entry
  // Entry IDs still live in repos (an rkey overwrite removes the older Alice entry).
  var activeIds: Set[int]
  // Subset of `activeIds` the PDS currently serves to the reader.
  var pdsServed: Set[int]
  var revoked: Set[str]
  // Entry Alice's devices last wrote cleanly.
  var honestHead: int
  // Head last accepted by a returning reader (`meta_high_water`).
  var seen: int
  var prevSeen: int
  var bobOwner: bool
  var lastAction: str

  // ── The reader ─────────────────────────────────────────────────────────

  def entry(i: int): Entry = entries.get(i)

  pure def onPath(path: List[int], i: int): bool =
    path.foldl(false, (found, x) => found or x == i)

  // Digests/IDs along the previously accepted branch `s`, if `s` and its
  // ancestors are present in `pool`.
  def acceptedBranch(pool: Set[int], s: int): int -> int =
    if (s == NONE or not(pool.contains(s))) Map()
    else entry(s).path.foldl(Map(), (acc, j) =>
      if (pool.contains(j)) acc.put(entry(j).seq, j) else acc
    )

  // One entry, judged against the entry it chains from.
  def locallyValid(i: int): bool = {
    val e = entry(i)
    val account = ACCOUNT_OF.get(e.device)
    val signerOk =
      if (e.parent == NONE) account == AUTHORITY
      else if (HARDENED) account == AUTHORITY and entry(e.parent).owners.contains(account)
      else entry(e.parent).owners.contains(account)
    val deviceOk = HARDENED or not(revoked.contains(e.device))
    signerOk and deviceOk
  }

  // Every entry back to entry 0 is present in `pool` and locally valid.
  def validIn(pool: Set[int], i: int): bool =
    entry(i).path.foldl(true, (ok, j) => ok and pool.contains(j) and locallyValid(j))

  // An entry in `pool` is vouched if its signer is unrevoked OR it was part
  // of `accepted` (`seen` branch).
  def vouchedIn(pool: Set[int], accepted: int -> int, j: int): bool =
    val e = entry(j)
    if (not(revoked.contains(e.device))) true
    else if (accepted.keys().contains(e.seq)) accepted.get(e.seq) == j
    else false

  def anchors(pool: Set[int], accepted: int -> int, j: int, i: int): bool =
    pool.contains(j)
      and validIn(pool, j)
      and vouchedIn(pool, accepted, j)
      and onPath(entry(j).path, i)

  def anchored(pool: Set[int], accepted: int -> int, i: int): bool =
    pool.contains(i)
      and validIn(pool, i)
      and (not(HARDENED) or pool.exists(j => anchors(pool, accepted, j, i)))

  def height(pool: Set[int], accepted: int -> int, i: int): int =
    pool.filter(j => anchors(pool, accepted, j, i)).fold(0, (h, j) =>
      if (entry(j).seq - entry(i).seq > h) entry(j).seq - entry(i).seq else h
    )

  def better(pool: Set[int], accepted: int -> int, a: int, b: int): bool =
    if (HARDENED)
      height(pool, accepted, a) > height(pool, accepted, b)
        or (height(pool, accepted, a) == height(pool, accepted, b) and entry(a).digest > entry(b).digest)
    else
      entry(a).digest > entry(b).digest

  // Models `MembershipLog::verify` walking from seq 0 on `pool` with `s`.
  def chosenHead(pool: Set[int], s: int): int =
    val acc = acceptedBranch(pool, s)
    range(0, MAX_ENTRIES).foldl(NONE, (cur, sq) => {
      val kids = pool.filter(i =>
        entry(i).seq == sq and entry(i).parent == cur and anchored(pool, acc, i)
      )
      if (kids.size() == 0) cur
      else if (acc.keys().contains(sq))
        if (kids.contains(acc.get(sq))) acc.get(sq) else cur
      else kids.fold(NONE, (best, i) =>
        if (best == NONE or better(pool, acc, i, best)) i else best
      )
    })

  // `verify` succeeds for `s` iff the chosen log is non-empty and still
  // contains `s` at `entry(s).seq`.
  def verifyOk(pool: Set[int], s: int): bool =
    val h = chosenHead(pool, s)
    h != NONE and (s == NONE or onPath(entry(h).path, s))

  def freshHead(pool: Set[int]): int = chosenHead(pool, NONE)

  // ── Actions ────────────────────────────────────────────────────────────

  action appendEntry(
    parent: int,
    device: str,
    owners: Set[str],
    digest: int,
    overwriteSameSeq: bool
  ): bool = {
    val id = entries.keys().size()
    val seq = if (parent == NONE) 0 else entry(parent).seq + 1
    val path = if (parent == NONE) List(id) else entry(parent).path.append(id)
    val repo = ACCOUNT_OF.get(device)
    val sameSeqOwn = activeIds.filter(k =>
      ACCOUNT_OF.get(entry(k).device) == repo and entry(k).seq == seq
    )
    val nextActive =
      if (overwriteSameSeq) activeIds.exclude(sameSeqOwn).union(Set(id))
      else activeIds.union(Set(id))
    all {
      id < MAX_ENTRIES,
      entries' = entries.put(id, {
        seq: seq,
        parent: parent,
        device: device,
        owners: owners,
        digest: digest,
        path: path,
      }),
      activeIds' = nextActive,
      pdsServed' =
        if (overwriteSameSeq) pdsServed.exclude(sameSeqOwn).union(Set(id))
        else pdsServed.union(Set(id)),
    }
  }

  action honest(owners: Set[str], nowBobOwner: bool, label: str): bool = all {
    nondet device = Set("laptop", "phone").exclude(revoked).oneOf()
    nondet digest = DIGESTS.oneOf()
    val id = entries.keys().size()
    all {
      appendEntry(honestHead, device, owners, digest, true),
      honestHead' = id,
      bobOwner' = nowBobOwner,
      revoked' = revoked,
      seen' = seen,
      prevSeen' = prevSeen,
      lastAction' = label,
    },
  }

  action init = all {
    entries' = Map(0 -> {
      seq: 0,
      parent: NONE,
      device: "laptop",
      owners: Set(AUTHORITY),
      digest: 0,
      path: List(0),
    }),
    activeIds' = Set(0),
    pdsServed' = Set(0),
    revoked' = Set(),
    honestHead' = 0,
    seen' = NONE,
    prevSeen' = NONE,
    bobOwner' = false,
    lastAction' = "init",
  }

  action shareBob = all {
    not(bobOwner),
    honest(Set(AUTHORITY, "bob"), true, "shareBob"),
  }

  action removeBob = all {
    bobOwner,
    honest(Set(AUTHORITY), false, "removeBob"),
  }

  // Revoke laptop from phone, optionally failing before phone writes its rotation entry.
  action revokeLaptop(rotationSucceeds: bool): bool = all {
    not(revoked.contains("laptop")),
    if (rotationSucceeds) all {
      nondet digest = DIGESTS.oneOf()
      val id = entries.keys().size()
      all {
        appendEntry(honestHead, "phone", entry(honestHead).owners, digest, true),
        honestHead' = id,
        revoked' = Set("laptop"),
        bobOwner' = bobOwner,
        seen' = seen,
        prevSeen' = prevSeen,
        lastAction' = "revoke_rotated",
      },
    } else all {
      entries' = entries,
      activeIds' = activeIds,
      pdsServed' = pdsServed,
      honestHead' = honestHead,
      revoked' = Set("laptop"),
      bobOwner' = bobOwner,
      seen' = seen,
      prevSeen' = prevSeen,
      lastAction' = "revoke_failed_rotation",
    },
  }

  // Phone later retries and appends a rotation entry over honestHead.
  action recoverRotation = all {
    revoked.contains("laptop"),
    nondet digest = DIGESTS.oneOf()
    val id = entries.keys().size()
    all {
      appendEntry(honestHead, "phone", entry(honestHead).owners, digest, true),
      honestHead' = id,
      revoked' = revoked,
      bobOwner' = bobOwner,
      seen' = seen,
      prevSeen' = prevSeen,
      lastAction' = "recover_rotation",
    },
  }

  // `phone` writes from a view that is one entry behind, so it aims at an
  // `s<seq>` that is already taken. Create-only refuses the write and changes
  // nothing; otherwise the older write replaces the newer entry.
  action staleWrite = all {
    honestHead > 0,
    not(revoked.contains("phone")),
    entry(honestHead).parent != NONE,
    if (CREATE_ONLY) all {
      entries' = entries,
      activeIds' = activeIds,
      pdsServed' = pdsServed,
      honestHead' = honestHead,
      revoked' = revoked,
      bobOwner' = bobOwner,
      seen' = seen,
      prevSeen' = prevSeen,
      lastAction' = "stale_write_refused",
    } else all {
      nondet digest = DIGESTS.oneOf()
      val id = entries.keys().size()
      all {
        appendEntry(entry(honestHead).parent, "phone", entry(honestHead).owners, digest, true),
        honestHead' = id,
        revoked' = revoked,
        bobOwner' = bobOwner,
        seen' = seen,
        prevSeen' = prevSeen,
        lastAction' = "stale_write_replaced",
      },
    },
  }

  // Bob or a stolen revoked laptop writes a forged entry anywhere.
  action forge = all {
    nondet device = (if (revoked.contains("laptop")) Set("bobdev", "laptop") else Set("bobdev")).oneOf()
    nondet parent = entries.keys().oneOf()
    nondet owners = Set(Set(AUTHORITY), Set(AUTHORITY, "bob"), Set("bob")).oneOf()
    nondet digest = DIGESTS.oneOf()
    all {
      appendEntry(parent, device, owners, digest, false),
      honestHead' = honestHead,
      revoked' = revoked,
      bobOwner' = bobOwner,
      seen' = seen,
      prevSeen' = prevSeen,
      lastAction' = "forge",
    },
  }

  // Malicious PDS serves any subset of live entries (withholding tails or prefixes).
  action pdsWithhold = all {
    nondet sub = activeIds.powerset().oneOf()
    all {
      pdsServed' = sub,
      entries' = entries,
      activeIds' = activeIds,
      revoked' = revoked,
      honestHead' = honestHead,
      bobOwner' = bobOwner,
      seen' = seen,
      prevSeen' = prevSeen,
      lastAction' = "pds_withhold",
    },
  }

  // Returning reader verifies `pdsServed` against `seen` and advances `seen`.
  action readerOpen = {
    val h = chosenHead(pdsServed, seen)
    all {
      verifyOk(pdsServed, seen),
      prevSeen' = seen,
      seen' = h,
      entries' = entries,
      activeIds' = activeIds,
      pdsServed' = pdsServed,
      revoked' = revoked,
      honestHead' = honestHead,
      bobOwner' = bobOwner,
      lastAction' = "reader_open",
    }
  }

  action step = any {
    shareBob,
    removeBob,
    nondet ok = Set(true, false).oneOf()
    revokeLaptop(ok),
    recoverRotation,
    staleWrite,
    forge,
    pdsWithhold,
    readerOpen,
  }

  // ── Safety Properties ──────────────────────────────────────────────────

  // A fresh device never follows a branch Alice did not write, even under
  // PDS withholding or failed post-revocation rotations.
  val noForkAccepted =
    val hFull = freshHead(activeIds)
    val hServed = freshHead(pdsServed)
    (hFull == NONE or onPath(entry(honestHead).path, hFull))
      and (hServed == NONE or onPath(entry(honestHead).path, hServed))

  // A returning device's `seen` head never rolls back or switches forks.
  val seenNeverRollsBack =
    if (seen == NONE or prevSeen == NONE) true
    else onPath(entry(seen).path, prevSeen)

  // Whenever Alice's path to `honestHead` is served and anchored by an active
  // device, a fresh device sees `honestHead`. (During a failed post-revocation
  // rotation without active anchor, `freshHead` safely stays `NONE`.)
  val freshDeviceSeesHead =
    val pathServed = entry(honestHead).path.foldl(true, (ok, j) => ok and pdsServed.contains(j))
    val activeAnchor = pdsServed.exists(j =>
      validIn(pdsServed, j)
        and not(revoked.contains(entry(j).device))
        and onPath(entry(j).path, honestHead)
    )
    (pathServed and (not(HARDENED) or activeAnchor)) implies freshHead(pdsServed) == honestHead

  // A returning device with `seen` continues accepting its already-verified
  // log even if the head device was revoked before rotation succeeded.
  val returningDeviceSurvivesFailedRotation =
    if (seen == NONE) true
    else
      entry(seen).path.foldl(true, (ok, j) => ok and pdsServed.contains(j) and locallyValid(j))
        implies verifyOk(pdsServed, seen)

  // When the host serves every live entry, a returning device's log still
  // verifies: Alice's own devices never remove an entry one of them accepted.
  val ownWritesNeverRollBack =
    (seen != NONE and pdsServed == activeIds) implies verifyOk(pdsServed, seen)

  val safety = and {
    noForkAccepted,
    seenNeverRollsBack,
    freshDeviceSeesHead,
    returningDeviceSurvivesFailedRotation,
    ownWritesNeverRollBack,
  }

  // Non-vacuity witnesses (expected to FAIL):
  val witnessNoSeenProgress = seen == NONE
  val witnessNoFailedRotation = lastAction != "revoke_failed_rotation"
  val witnessNoStaleWrite = lastAction != "stale_write_refused"
}

// Dern as built.
module membershipLog {
  import membershipLogSpec(HARDENED = true, CREATE_ONLY = true).*
}

// Entries as they were written before: a device with an older view replaced a
// newer entry, and devices that had accepted it refused the vault for good.
module membershipLogOverwriting {
  import membershipLogSpec(HARDENED = true, CREATE_ONLY = false).*
}

// The rule up to 07d154d: Bob's ground fork wins on fresh devices, and a
// revoked laptop's entries leave fresh devices without a head.
module membershipLogAsBefore {
  import membershipLogSpec(HARDENED = false, CREATE_ONLY = false).*
}
