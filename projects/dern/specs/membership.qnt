// -*- mode: Bluespec; -*-
/**
 * Dern vault membership, key epochs and time-limited grants.
 *
 * Models `dern_core::membership`, `dern_core::rotation` and the sharing
 * use cases in `dern_core::engine`: the authority shares, demotes, removes
 * and sweeps expired members; every account keeps every key it was ever
 * given; and anyone may write an item version under any key they hold, as a
 * malicious client would. Readers accept a version only if it is under the
 * current epoch and its author could write during that epoch
 * (`view::authenticate` + `view::resolve_item`).
 *
 * Run:
 *   quint run specs/membership.qnt --invariant=safety --max-steps=25 --max-samples=20000
 *   quint verify specs/membership.qnt --invariant=safety --max-steps=8
 *
 * Set ROTATE_ON_DEMOTION to false to see why demotion must rotate the key.
 */
module membershipSpec {
  // Whether lowering a member's role rotates the key, as Dern does.
  const ROTATE_ON_DEMOTION: bool

  type Role = Reader | Writer | Owner

  pure val AUTHORITY = "alice"
  pure val ACCOUNTS = Set("alice", "bob", "carol")
  pure val OTHERS = ACCOUNTS.exclude(Set(AUTHORITY))
  pure val TTLS = Set(0, 1, 2) // 0 = no expiry
  pure val MAX_TIME = 4

  pure def rank(r: Role): int = match r {
    | Reader => 1
    | Writer => 2
    | Owner => 3
  }
  pure def canWrite(r: Role): bool = rank(r) >= 2

  type Write = { author: str, epoch: int }

  var epoch: int
  var members: str -> Role
  var expiry: str -> int
  // The highest role each account held during each epoch (`role_during`).
  var epochRoles: int -> (str -> Role)
  // Epochs whose key each account has seen. Keys are never forgotten.
  var held: str -> Set[int]
  var now: int
  var writes: Set[Write]
  var lastAction: str

  // ── Helpers ────────────────────────────────────────────────────────────

  def roleDuring(d: str, e: int): Role =
    if (epochRoles.keys().contains(e) and epochRoles.get(e).keys().contains(d)) epochRoles.get(e).get(d) else Reader

  def heldDuring(d: str, e: int): bool =
    epochRoles.keys().contains(e) and epochRoles.get(e).keys().contains(d)

  // What every reader shows: writes under the current epoch by someone who
  // could write in it.
  def accepted(w: Write): bool =
    w.epoch == epoch and heldDuring(w.author, w.epoch) and canWrite(roleDuring(w.author, w.epoch))

  pure def giveKey(ks: str -> Set[int], who: Set[str], e: int): str -> Set[int] =
    ks.keys().mapBy(d => if (who.contains(d)) ks.get(d).union(Set(e)) else ks.get(d))

  // Rotation: a new epoch whose key goes only to the remaining members.
  action rotateTo(newMembers: str -> Role, newExpiry: str -> int, label: str): bool = all {
    epoch' = epoch + 1,
    members' = newMembers,
    expiry' = newExpiry,
    epochRoles' = epochRoles.put(epoch + 1, newMembers),
    held' = giveKey(held, newMembers.keys(), epoch + 1),
    now' = now,
    writes' = writes,
    lastAction' = label,
  }

  // ── Actions ────────────────────────────────────────────────────────────

  action init = all {
    epoch' = 1,
    members' = Map(AUTHORITY -> Owner),
    expiry' = Map(),
    epochRoles' = Map(1 -> Map(AUTHORITY -> Owner)),
    held' = ACCOUNTS.mapBy(d => if (d == AUTHORITY) Set(1) else Set()),
    now' = 0,
    writes' = Set(),
    lastAction' = "init",
  }

  action share(d: str, r: Role, ttl: int): bool = {
    val nextMembers = members.put(d, r)
    val nextExpiry = if (ttl > 0) expiry.put(d, now + ttl) else expiry.keys().exclude(Set(d)).mapBy(x => expiry.get(x))
    val demotion = members.keys().contains(d) and rank(members.get(d)) > rank(r)
    if (demotion and ROTATE_ON_DEMOTION)
      rotateTo(nextMembers, nextExpiry, "demote")
    else all {
      epoch' = epoch,
      members' = nextMembers,
      expiry' = nextExpiry,
      epochRoles' = epochRoles.put(epoch, epochRoles.get(epoch).put(d,
        if (epochRoles.get(epoch).keys().contains(d) and rank(epochRoles.get(epoch).get(d)) > rank(r))
          epochRoles.get(epoch).get(d)
        else r)),
      held' = giveKey(held, Set(d), epoch),
      now' = now,
      writes' = writes,
      lastAction' = "share",
    }
  }

  action unshare(d: str): bool = all {
    members.keys().contains(d),
    rotateTo(
      members.keys().exclude(Set(d)).mapBy(x => members.get(x)),
      expiry.keys().exclude(Set(d)).mapBy(x => expiry.get(x)),
      "unshare"
    ),
  }

  action sweep: bool = {
    val expired = expiry.keys().filter(d => expiry.get(d) <= now)
    all {
      expired.size() > 0,
      rotateTo(
        members.keys().exclude(expired).mapBy(x => members.get(x)),
        expiry.keys().exclude(expired).mapBy(x => expiry.get(x)),
        "sweep"
      ),
    }
  }

  action tick: bool = all {
    now < MAX_TIME,
    now' = now + 1,
    epoch' = epoch, members' = members, expiry' = expiry, epochRoles' = epochRoles,
    held' = held, writes' = writes, lastAction' = "tick",
  }

  // Anyone writes under any key they hold, honest or not.
  action write(d: str, e: int): bool = all {
    held.get(d).contains(e),
    writes' = writes.union(Set({ author: d, epoch: e })),
    epoch' = epoch, members' = members, expiry' = expiry, epochRoles' = epochRoles,
    held' = held, now' = now, lastAction' = "write",
  }

  action step = any {
    nondet d = OTHERS.oneOf()
    nondet r = Set(Reader, Writer, Owner).oneOf()
    nondet ttl = TTLS.oneOf()
    share(d, r, ttl),
    nondet d = OTHERS.oneOf()
    unshare(d),
    sweep,
    tick,
    nondet d = ACCOUNTS.oneOf()
    nondet e = 1.to(epoch).oneOf()
    write(d, e),
  }

  // ── Properties ─────────────────────────────────────────────────────────

  // The authority is always an owner.
  val authorityIsOwner = members.get(AUTHORITY) == Owner

  // Nobody outside the vault holds its current key.
  val outsidersLackCurrentKey =
    ACCOUNTS.forall(d => not(members.keys().contains(d)) implies not(held.get(d).contains(epoch)))

  // Every write readers accept comes from a current member who may write.
  val acceptedWritesAreFromCurrentWriters =
    writes.forall(w => accepted(w) implies (members.keys().contains(w.author) and canWrite(members.get(w.author))))

  // After a sweep, no expired grant remains.
  val sweepLeavesNoExpired =
    lastAction == "sweep" implies members.keys().forall(d => not(expiry.keys().contains(d)) or expiry.get(d) > now)

  // Expiries only ever name members.
  val expiriesNameMembers = expiry.keys().forall(d => members.keys().contains(d))

  val safety = and {
    authorityIsOwner,
    outsidersLackCurrentKey,
    acceptedWritesAreFromCurrentWriters,
    sweepLeavesNoExpired,
    expiriesNameMembers,
  }
}

// Dern as built.
module membership {
  import membershipSpec(ROTATE_ON_DEMOTION = true).*
}

// The same model without rotation on demotion: `quint run` finds a demoted
// writer whose writes are still accepted.
module membershipWithoutDemotionRotation {
  import membershipSpec(ROTATE_ON_DEMOTION = false).*
}
