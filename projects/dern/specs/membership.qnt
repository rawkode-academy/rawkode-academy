// -*- mode: Bluespec; -*-
/**
 * Dern vault membership, key epochs, 4-step non-atomic `Rotation` FSM,
 * crash-resumable rotation with racing writers, and time-limited grants.
 *
 * Models `dern_core::membership`, `dern_core::rotation` (`RevokingAccess ->
 * WrappingKeys -> Reencrypting -> Activating`), `engine` crash/resume +
 * pre-Activate re-sync, and `view::build` post-expiry write rejection.
 *
 * Run:
 *   quint run specs/membership.qnt --main=membership --invariant=safety --max-steps=25 --max-samples=20000
 *   quint verify specs/membership.qnt --main=membership --invariant=safety --max-steps=10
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
  pure val MAX_EPOCH = 5
  pure val MAX_VERSION = 12

  pure def rank(r: Role): int = match r {
    | Reader => 1
    | Writer => 2
    | Owner => 3
  }
  pure def canWrite(r: Role): bool = rank(r) >= 2

  type Write = {
    author: str,
    epoch: int,
    version: int,
    createdAt: int,
  }

  type Plan = {
    newEpoch: int,
    removed: Set[str],
    newMembers: str -> Role,
    newExpiry: str -> int,
    fromSweep: bool,
    sweepAt: int,
  }

  type RotState =
    | Idle
    | RevokingAccess(Plan)
    | WrappingKeys(Plan)
    | Reencrypting(Plan)
    | Activating(Plan)

  var epoch: int
  var members: str -> Role
  var expiry: str -> int
  var epochRoles: int -> (str -> Role)
  var epochExpiries: int -> (str -> int)
  var spaceAllowed: Set[str]
  // Epochs whose key each account has seen. Keys are never forgotten.
  var held: str -> Set[int]
  var now: int
  var writes: Set[Write]
  var rotState: RotState
  var lastSweepAt: int
  var lastAction: str

  // ── Helpers ────────────────────────────────────────────────────────────

  def roleDuring(d: str, e: int): Role =
    if (epochRoles.keys().contains(e) and epochRoles.get(e).keys().contains(d))
      epochRoles.get(e).get(d)
    else
      Reader

  def heldDuring(d: str, e: int): bool =
    epochRoles.keys().contains(e) and epochRoles.get(e).keys().contains(d)

  def hasExpiryDuring(d: str, e: int): bool =
    epochExpiries.keys().contains(e) and epochExpiries.get(e).keys().contains(d)

  def expiryDuring(d: str, e: int): int =
    if (hasExpiryDuring(d, e)) epochExpiries.get(e).get(d) else 0

  // Enforces `expires_at` against both the record's signed `createdAt` and
  // the reader's clock (`now`), rejecting post-expiry writes.
  def notExpired(d: str, e: int, stampedAt: int): bool =
    not(hasExpiryDuring(d, e))
      or (stampedAt < expiryDuring(d, e) and now < expiryDuring(d, e))

  // What every reader accepts: writes under the current epoch by someone who
  // could write in it and whose grant has not expired.
  def accepted(w: Write): bool =
    w.epoch == epoch
      and heldDuring(w.author, w.epoch)
      and canWrite(roleDuring(w.author, w.epoch))
      and notExpired(w.author, w.epoch, w.createdAt)

  pure def giveKey(ks: str -> Set[int], who: Set[str], e: int): str -> Set[int] =
    ks.keys().mapBy(d => if (who.contains(d)) ks.get(d).union(Set(e)) else ks.get(d))

  pure def maxVersionAll(ws: Set[Write]): int =
    ws.fold(0, (m, w) => if (w.version > m) w.version else m)

  pure def maxVersionEpoch(ws: Set[Write], e: int): int =
    ws.filter(w => w.epoch == e).fold(0, (m, w) => if (w.version > m) w.version else m)

  // Starts the 4-step non-atomic Rotation FSM (persisted in TrustStore).
  action planRotation(
    newMembers: str -> Role,
    newExpiry: str -> int,
    removed: Set[str],
    fromSweep: bool,
    sweepAt: int,
    label: str
  ): bool = all {
    rotState == Idle,
    epoch < MAX_EPOCH,
    rotState' = RevokingAccess({
      newEpoch: epoch + 1,
      removed: removed,
      newMembers: newMembers,
      newExpiry: newExpiry,
      fromSweep: fromSweep,
      sweepAt: sweepAt,
    }),
    epoch' = epoch,
    members' = members,
    expiry' = expiry,
    epochRoles' = epochRoles,
    epochExpiries' = epochExpiries,
    spaceAllowed' = spaceAllowed,
    held' = held,
    now' = now,
    writes' = writes,
    lastSweepAt' = lastSweepAt,
    lastAction' = label,
  }

  // ── Actions ────────────────────────────────────────────────────────────

  action init = all {
    epoch' = 1,
    members' = Map(AUTHORITY -> Owner),
    expiry' = Map(),
    epochRoles' = Map(1 -> Map(AUTHORITY -> Owner)),
    epochExpiries' = Map(1 -> Map()),
    spaceAllowed' = Set(AUTHORITY),
    held' = ACCOUNTS.mapBy(d => if (d == AUTHORITY) Set(1) else Set()),
    now' = 0,
    writes' = Set(),
    rotState' = Idle,
    lastSweepAt' = -1,
    lastAction' = "init",
  }

  action share(d: str, r: Role, ttl: int): bool = {
    val nextMembers = members.put(d, r)
    val nextExpiry =
      if (ttl > 0) expiry.put(d, now + ttl)
      else expiry.keys().exclude(Set(d)).mapBy(x => expiry.get(x))
    val demotion =
      if (members.keys().contains(d)) rank(members.get(d)) > rank(r)
      else false
    if (demotion and ROTATE_ON_DEMOTION)
      planRotation(nextMembers, nextExpiry, Set(), false, -1, "demote_plan")
    else all {
      rotState == Idle,
      epoch' = epoch,
      members' = nextMembers,
      expiry' = nextExpiry,
      epochRoles' = epochRoles.put(epoch, epochRoles.get(epoch).put(d,
        if (epochRoles.get(epoch).keys().contains(d))
          if (rank(epochRoles.get(epoch).get(d)) > rank(r)) epochRoles.get(epoch).get(d) else r
        else r)),
      epochExpiries' = epochExpiries.put(epoch, nextExpiry),
      spaceAllowed' = spaceAllowed.union(Set(d)),
      held' = giveKey(held, Set(d), epoch),
      now' = now,
      writes' = writes,
      rotState' = Idle,
      lastSweepAt' = lastSweepAt,
      lastAction' = "share",
    }
  }

  action unshare(d: str): bool = all {
    rotState == Idle,
    members.keys().contains(d),
    planRotation(
      members.keys().exclude(Set(d)).mapBy(x => members.get(x)),
      expiry.keys().exclude(Set(d)).mapBy(x => expiry.get(x)),
      Set(d),
      false,
      -1,
      "unshare_plan"
    ),
  }

  action sweep: bool = {
    val expired = expiry.keys().filter(d => expiry.get(d) <= now)
    all {
      rotState == Idle,
      expired.size() > 0,
      planRotation(
        members.keys().exclude(expired).mapBy(x => members.get(x)),
        expiry.keys().exclude(expired).mapBy(x => expiry.get(x)),
        expired,
        true,
        now,
        "sweep_plan"
      ),
    }
  }

  // Step 1: RevokingAccess -> WrappingKeys
  action stepRevokeAccess: bool = match rotState {
    | RevokingAccess(p) => all {
        spaceAllowed' = spaceAllowed.exclude(p.removed),
        rotState' = WrappingKeys(p),
        epoch' = epoch,
        members' = members,
        expiry' = expiry,
        epochRoles' = epochRoles,
        epochExpiries' = epochExpiries,
        held' = held,
        now' = now,
        writes' = writes,
        lastSweepAt' = lastSweepAt,
        lastAction' = "rot_revoke",
      }
    | _ => all { false, epoch' = epoch, members' = members, expiry' = expiry, epochRoles' = epochRoles, epochExpiries' = epochExpiries, spaceAllowed' = spaceAllowed, held' = held, now' = now, writes' = writes, rotState' = rotState, lastSweepAt' = lastSweepAt, lastAction' = lastAction }
  }

  // Step 2: WrappingKeys -> Reencrypting
  action stepWrapKeys: bool = match rotState {
    | WrappingKeys(p) => all {
        held' = giveKey(held, p.newMembers.keys(), p.newEpoch),
        rotState' = Reencrypting(p),
        epoch' = epoch,
        members' = members,
        expiry' = expiry,
        epochRoles' = epochRoles,
        epochExpiries' = epochExpiries,
        spaceAllowed' = spaceAllowed,
        now' = now,
        writes' = writes,
        lastSweepAt' = lastSweepAt,
        lastAction' = "rot_wrap",
      }
    | _ => all { false, epoch' = epoch, members' = members, expiry' = expiry, epochRoles' = epochRoles, epochExpiries' = epochExpiries, spaceAllowed' = spaceAllowed, held' = held, now' = now, writes' = writes, rotState' = rotState, lastSweepAt' = lastSweepAt, lastAction' = lastAction }
  }

  // Step 3: Reencrypting -> Activating
  action stepReencrypt: bool = match rotState {
    | Reencrypting(p) => {
        val nextV = maxVersionAll(writes) + 1
        all {
          nextV <= MAX_VERSION,
          writes' = writes.union(Set({
            author: AUTHORITY,
            epoch: p.newEpoch,
            version: nextV,
            createdAt: now,
          })),
          rotState' = Activating(p),
          epoch' = epoch,
          members' = members,
          expiry' = expiry,
          epochRoles' = epochRoles,
          epochExpiries' = epochExpiries,
          spaceAllowed' = spaceAllowed,
          held' = held,
          now' = now,
          lastSweepAt' = lastSweepAt,
          lastAction' = "rot_reencrypt",
        }
      }
    | _ => all { false, epoch' = epoch, members' = members, expiry' = expiry, epochRoles' = epochRoles, epochExpiries' = epochExpiries, spaceAllowed' = spaceAllowed, held' = held, now' = now, writes' = writes, rotState' = rotState, lastSweepAt' = lastSweepAt, lastAction' = lastAction }
  }

  // Step 4: Re-sync concurrent writer updates made under old epoch, re-encrypt
  // if any raced ahead, then publish the activating MetaRecord (`epoch' = p.newEpoch`).
  action stepActivate: bool = match rotState {
    | Activating(p) => {
        val raced = maxVersionEpoch(writes, epoch) >= maxVersionEpoch(writes, p.newEpoch)
        val nextV = maxVersionAll(writes) + 1
        all {
          not(raced) or nextV <= MAX_VERSION,
          writes' =
            if (raced)
              writes.union(Set({
                author: AUTHORITY,
                epoch: p.newEpoch,
                version: nextV,
                createdAt: now,
              }))
            else
              writes,
          epoch' = p.newEpoch,
          members' = p.newMembers,
          expiry' = p.newExpiry,
          epochRoles' = epochRoles.put(p.newEpoch, p.newMembers),
          epochExpiries' = epochExpiries.put(p.newEpoch, p.newExpiry),
          rotState' = Idle,
          spaceAllowed' = spaceAllowed,
          held' = held,
          now' = now,
          lastSweepAt' = if (p.fromSweep) p.sweepAt else lastSweepAt,
          lastAction' = if (p.fromSweep) "sweep_done" else "rot_activate",
        }
      }
    | _ => all { false, epoch' = epoch, members' = members, expiry' = expiry, epochRoles' = epochRoles, epochExpiries' = epochExpiries, spaceAllowed' = spaceAllowed, held' = held, now' = now, writes' = writes, rotState' = rotState, lastSweepAt' = lastSweepAt, lastAction' = lastAction }
  }

  // Mid-rotation crash: process dies, TrustStore retains `rotState` to resume later.
  action crash: bool = all {
    rotState != Idle,
    epoch' = epoch,
    members' = members,
    expiry' = expiry,
    epochRoles' = epochRoles,
    epochExpiries' = epochExpiries,
    spaceAllowed' = spaceAllowed,
    held' = held,
    now' = now,
    writes' = writes,
    rotState' = rotState,
    lastSweepAt' = lastSweepAt,
    lastAction' = "crash",
  }

  action tick: bool = all {
    now < MAX_TIME,
    now' = now + 1,
    epoch' = epoch,
    members' = members,
    expiry' = expiry,
    epochRoles' = epochRoles,
    epochExpiries' = epochExpiries,
    spaceAllowed' = spaceAllowed,
    held' = held,
    writes' = writes,
    rotState' = rotState,
    lastSweepAt' = lastSweepAt,
    lastAction' = "tick",
  }

  // Anyone writes under any epoch key they hold (including racing during
  // Reencrypting/Activating under the old epoch, or forging `createdAt`).
  action write(d: str, e: int, stampedAt: int): bool = {
    val nextV = maxVersionEpoch(writes, e) + 1
    all {
      held.get(d).contains(e),
      nextV <= MAX_VERSION,
      writes' = writes.union(Set({
        author: d,
        epoch: e,
        version: nextV,
        createdAt: stampedAt,
      })),
      epoch' = epoch,
      members' = members,
      expiry' = expiry,
      epochRoles' = epochRoles,
      epochExpiries' = epochExpiries,
      spaceAllowed' = spaceAllowed,
      held' = held,
      now' = now,
      rotState' = rotState,
      lastSweepAt' = lastSweepAt,
      lastAction' = "write",
    }
  }

  action step = any {
    nondet d = OTHERS.oneOf()
    nondet r = Set(Reader, Writer, Owner).oneOf()
    nondet ttl = TTLS.oneOf()
    share(d, r, ttl),
    nondet d = OTHERS.oneOf()
    unshare(d),
    sweep,
    stepRevokeAccess,
    stepWrapKeys,
    stepReencrypt,
    stepActivate,
    crash,
    tick,
    nondet d = ACCOUNTS.oneOf()
    nondet e = held.get(d).oneOf()
    nondet stampedAt = 0.to(MAX_TIME).oneOf()
    write(d, e, stampedAt),
  }

  // ── Properties ─────────────────────────────────────────────────────────

  // The authority is always an owner.
  val authorityIsOwner = members.get(AUTHORITY) == Owner

  // Nobody outside the vault holds its current active epoch key.
  val outsidersLackCurrentKey =
    ACCOUNTS.forall(d => not(members.keys().contains(d)) implies not(held.get(d).contains(epoch)))

  // Every write readers accept comes from a current non-expired writer.
  val acceptedWritesAreFromCurrentWriters =
    writes.forall(w =>
      accepted(w) implies (
        members.keys().contains(w.author)
        and canWrite(members.get(w.author))
        and notExpired(w.author, w.epoch, w.createdAt)
      )
    )

  // After a sweep completes, no member whose grant had expired by that sweep
  // remains (and any grant expiring later is blocked from writing by `notExpired`).
  val sweepLeavesNoExpired =
    lastAction == "sweep_done" implies
      members.keys().forall(d => not(expiry.keys().contains(d)) or expiry.get(d) > lastSweepAt)

  // Expiries only ever name members.
  val expiriesNameMembers = expiry.keys().forall(d => members.keys().contains(d))

  // Pre-Activate re-sync guarantees no writer update during Reencrypt is lost
  // or shadowed by a lower-version re-encryption when a rotation activates
  // (subsequent writes under dead epochs by removed keys are ignored by readers).
  val noLostRacingWrites =
    (lastAction == "rot_activate" or lastAction == "sweep_done") implies
      maxVersionEpoch(writes, epoch) > maxVersionEpoch(writes, epoch - 1)

  // Persisted rotation plan always maintains authority and excludes removed members.
  val rotationPlanConsistent = match rotState {
    | Idle => true
    | RevokingAccess(p) =>
        p.newEpoch == epoch + 1
        and p.newMembers.get(AUTHORITY) == Owner
        and p.removed.forall(d => not(p.newMembers.keys().contains(d)))
    | WrappingKeys(p) =>
        p.newEpoch == epoch + 1
        and p.newMembers.get(AUTHORITY) == Owner
        and p.removed.forall(d => not(p.newMembers.keys().contains(d)))
    | Reencrypting(p) =>
        p.newEpoch == epoch + 1
        and p.newMembers.get(AUTHORITY) == Owner
        and p.removed.forall(d => not(p.newMembers.keys().contains(d)))
    | Activating(p) =>
        p.newEpoch == epoch + 1
        and p.newMembers.get(AUTHORITY) == Owner
        and p.removed.forall(d => not(p.newMembers.keys().contains(d)))
  }

  val safety = and {
    authorityIsOwner,
    outsidersLackCurrentKey,
    acceptedWritesAreFromCurrentWriters,
    sweepLeavesNoExpired,
    expiriesNameMembers,
    noLostRacingWrites,
    rotationPlanConsistent,
  }

  // Reachability witnesses (expected to FAIL):
  val witnessNoRotation = epoch < 2
  val witnessNoCrash = lastAction != "crash"
}

// Dern as built.
module membership {
  import membershipSpec(ROTATE_ON_DEMOTION = true).*
}

// Without rotation on demotion: `quint` finds a demoted writer whose writes
// remain accepted under the unrotated epoch key.
module membershipWithoutDemotionRotation {
  import membershipSpec(ROTATE_ON_DEMOTION = false).*
}
