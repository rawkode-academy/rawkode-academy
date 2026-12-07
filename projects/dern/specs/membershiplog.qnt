// -*- mode: Bluespec; -*-
/**
 * Dern's membership log as a reader on a fresh device sees it.
 *
 * Models `dern_core::membership::MembershipLog::verify` with no `seen` head,
 * which is what a newly paired or recovered device has. Alice is the space
 * authority with a laptop and a phone. She shares the vault with Bob as a
 * co-owner and later removes him, and she may revoke her laptop from the
 * phone; revoking rotates every vault, which appends an entry from the
 * phone (`Engine::revoke_device`).
 *
 * The attackers write whatever entries they like, at any position, with any
 * digest (a digest covers a signature and a random nonce, so it can be
 * ground for free): Bob at any time, and a thief holding the laptop's key
 * once the laptop is revoked. The host serves every entry to everyone.
 *
 * Run:
 *   quint run specs/membershiplog.qnt --main=membershipLog --invariant=safety --max-steps=8
 *
 * `membershipLogAsBefore` is the rule up to 07d154d: any owner listed in the
 * previous entry may sign, a fork goes to the higher digest, and a fresh
 * device refuses every entry from a revoked device. `quint run` finds Bob's
 * fork winning, and a fresh device stuck behind the head after a revocation.
 */
module membershipLogSpec {
  // true: the rule as built now. false: the rule up to 07d154d.
  const HARDENED: bool

  pure val AUTHORITY = "alice"
  pure val ACCOUNT_OF = Map("laptop" -> "alice", "phone" -> "alice", "bobdev" -> "bob")
  pure val DIGESTS = 0.to(3)
  pure val MAX_ENTRIES = 7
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
  var revoked: Set[str]
  // The entry Alice's devices last wrote: the head every reader should see.
  var honestHead: int
  var bobOwner: bool

  // ── The reader ─────────────────────────────────────────────────────────

  def entry(i: int): Entry = entries.get(i)

  pure def onPath(path: List[int], i: int): bool = path.foldl(false, (found, x) => found or x == i)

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

  // Every entry back to entry 0 checks out.
  def valid(i: int): bool = entry(i).path.foldl(true, (ok, j) => ok and locallyValid(j))

  // Hardened only: an entry counts once an active device's entry chains over it.
  def anchors(j: int, i: int): bool =
    valid(j) and not(revoked.contains(entry(j).device)) and onPath(entry(j).path, i)

  def anchored(i: int): bool =
    valid(i) and (not(HARDENED) or entries.keys().exists(j => anchors(j, i)))

  // How far past `i` the anchored branch through it reaches.
  def height(i: int): int =
    entries.keys().filter(j => anchors(j, i)).fold(0, (h, j) => if (entry(j).seq - entry(i).seq > h) entry(j).seq - entry(i).seq else h)

  def better(a: int, b: int): bool =
    if (HARDENED) height(a) > height(b) or (height(a) == height(b) and entry(a).digest > entry(b).digest)
    else entry(a).digest > entry(b).digest

  // The head a fresh device settles on, walking from entry 0.
  def freshHead: int =
    range(0, MAX_ENTRIES).foldl(NONE, (cur, s) => {
      val kids = entries.keys().filter(i => entry(i).seq == s and entry(i).parent == cur and anchored(i))
      if (kids.size() == 0) cur
      else kids.fold(NONE, (best, i) => if (best == NONE or better(i, best)) i else best)
    })

  // ── Writing entries ────────────────────────────────────────────────────

  action addEntry(parent: int, device: str, owners: Set[str], digest: int): bool = {
    val id = entries.keys().size()
    val seq = if (parent == NONE) 0 else entry(parent).seq + 1
    val path = if (parent == NONE) List(id) else entry(parent).path.append(id)
    all {
      id < MAX_ENTRIES,
      entries' = entries.put(id, { seq: seq, parent: parent, device: device, owners: owners, digest: digest, path: path }),
    }
  }

  // Alice writes on her head from a device she has not revoked.
  action honest(owners: Set[str], nowBobOwner: bool): bool = all {
    nondet device = Set("laptop", "phone").exclude(revoked).oneOf()
    nondet digest = DIGESTS.oneOf()
    addEntry(honestHead, device, owners, digest),
    honestHead' = entries.keys().size(),
    bobOwner' = nowBobOwner,
    revoked' = revoked,
  }

  action init = all {
    entries' = Map(0 -> { seq: 0, parent: NONE, device: "laptop", owners: Set(AUTHORITY), digest: 0, path: List(0) }),
    revoked' = Set(),
    honestHead' = 0,
    bobOwner' = false,
  }

  action shareBob = all { not(bobOwner), honest(Set(AUTHORITY, "bob"), true) }

  action removeBob = all { bobOwner, honest(Set(AUTHORITY), false) }

  // Revoke the laptop from the phone; the phone then rotates the vault.
  action revokeLaptop = all {
    not(revoked.contains("laptop")),
    nondet digest = DIGESTS.oneOf()
    addEntry(honestHead, "phone", entry(honestHead).owners, digest),
    honestHead' = entries.keys().size(),
    revoked' = Set("laptop"),
    bobOwner' = bobOwner,
  }

  // Bob or the laptop's thief writes any entry anywhere.
  action forge = all {
    nondet device = (if (revoked.contains("laptop")) Set("bobdev", "laptop") else Set("bobdev")).oneOf()
    nondet parent = entries.keys().oneOf()
    nondet owners = Set(Set(AUTHORITY), Set(AUTHORITY, "bob"), Set("bob")).oneOf()
    nondet digest = DIGESTS.oneOf()
    addEntry(parent, device, owners, digest),
    honestHead' = honestHead,
    revoked' = revoked,
    bobOwner' = bobOwner,
  }

  action step = any { shareBob, removeBob, revokeLaptop, forge }

  // ── Properties ─────────────────────────────────────────────────────────

  // A fresh device never follows a branch Alice did not write: it sees her
  // head, an older entry of hers, or nothing.
  val noForkAccepted =
    freshHead == NONE or onPath(entry(honestHead).path, freshHead)

  // A fresh device sees exactly the head Alice wrote last.
  val freshDeviceSeesHead = freshHead == honestHead

  val safety = noForkAccepted and freshDeviceSeesHead
}

// Dern as built.
module membershipLog {
  import membershipLogSpec(HARDENED = true).*
}

// The rule up to 07d154d: Bob's ground fork wins on fresh devices, and a
// revoked laptop's entries leave fresh devices without a head.
module membershipLogAsBefore {
  import membershipLogSpec(HARDENED = false).*
}
