// -*- mode: Bluespec; -*-
/**
 * Items saved while a vault's key is being rotated
 * (`dern_core::engine` `restore_left_behind`, `view::left_behind`).
 *
 * A rotation re-encrypts what it sees at its last sync, then publishes the
 * entry that makes the new epoch current. Readers show only versions under
 * the current epoch, so a save under the old key that lands after that sync
 * would drop out of the vault. The next writer or authority to open the
 * vault writes it again under the new key, on top of the version left
 * behind.
 *
 * One item. Each version records the versions it takes into account, itself
 * included. Writers may be offline between their sync and their save, and a
 * writer may never come back.
 *
 * Run:
 *   quint run specs/leftbehind.qnt --main=leftBehind --invariant=safety --max-steps=16
 *   quint verify specs/leftbehind.qnt --main=leftBehind --invariant=safety --max-steps=8
 */
module leftBehindSpec {
  // Whether opening a vault restores what a rotation left behind.
  const RESTORE: bool
  // Whether a member's versions count only while they can still write.
  const CHECK_WRITER: bool

  pure val WRITERS = Set("alice", "bob")
  pure val MAX_EPOCH = 3
  pure val MAX_SAVES = 4

  type Version = {
    id: int,
    epoch: int,
    version: int,
    author: str,
    // Saves this version takes into account.
    holds: Set[int],
    // Written by a member who had already lost access.
    forged: bool,
  }

  var epoch: int
  var versions: Set[Version]
  // What each writer saw at their last sync: the epoch, and the version to
  // build on (a set with at most one element).
  var sawEpoch: str -> int
  var sawTop: str -> Set[Version]
  // The versions the running rotation saw (empty set of sets: none running).
  var rotating: Set[Set[Version]]
  var bobWrites: bool
  var saves: int
  var lastAction: str

  pure def newest(vs: Set[Version]): Set[Version] =
    vs.filter(v => vs.forall(o => o.version < v.version or
      (o.version == v.version and o.id <= v.id)))

  def current: Set[Version] = versions.filter(v => v.epoch == epoch)

  def mayWrite(who: str): bool = who == "alice" or bobWrites

  // The height the current epoch carries on from.
  def carried: int = versions
    .filter(v => v.epoch < epoch and current.exists(c => c.holds.contains(v.id)))
    .fold(0, (m, v) => if (v.version > m) v.version else m)

  // Every save under an earlier key that no current version takes into
  // account.
  def leftBehind: Set[Version] = versions.filter(v => and {
    v.epoch < epoch,
    not(CHECK_WRITER) or (mayWrite(v.author)),
    not(current.exists(c => c.holds.contains(v.id))),
    v.version > carried,
    // Nobody edited the item since the rotation: all it has in this epoch
    // is the rotation's own re-encryption, or nothing.
    current.size() <= 1,
  })

  def nextId: int = versions.size()

  action init = all {
    epoch' = 1,
    versions' = Set(),
    sawEpoch' = WRITERS.mapBy(_ => 1),
    sawTop' = WRITERS.mapBy(_ => Set()),
    rotating' = Set(),
    bobWrites' = true,
    saves' = 0,
    lastAction' = "init",
  }

  // Opens the vault, restoring what was left behind if there is any.
  action open(who: str): bool = {
    val left = newest(leftBehind)
    val restores = RESTORE and rotating == Set() and mayWrite(who) and left.size() > 0
    val added = if (not(restores)) Set() else left.map(v => {
      id: nextId,
      epoch: epoch,
      version: current.fold(v.version, (m, c) => if (c.version > m) c.version else m) + 1,
      author: who,
      holds: v.holds.union(Set(nextId)),
      forged: v.forged,
    })
    all {
      mayWrite(who),
      versions' = versions.union(added),
      sawEpoch' = sawEpoch.set(who, epoch),
      sawTop' = sawTop.set(who, newest(current.union(added))),
      epoch' = epoch,
      rotating' = rotating,
      bobWrites' = bobWrites,
      saves' = saves,
      lastAction' = if (restores) "restore" else "open",
    }
  }

  // Saves on top of what `who` last saw, under the key they last saw.
  action save(who: str): bool = {
    val base = sawTop.get(who)
    val v = {
      id: nextId,
      epoch: sawEpoch.get(who),
      version: base.fold(0, (_, b) => b.version) + 1,
      author: who,
      holds: base.fold(Set(), (_, b) => b.holds).union(Set(nextId)),
      forged: not(mayWrite(who)),
    }
    all {
      saves < MAX_SAVES,
      versions' = versions.union(Set(v)),
      sawTop' = sawTop.set(who, Set(v)),
      saves' = saves + 1,
      epoch' = epoch,
      sawEpoch' = sawEpoch,
      rotating' = rotating,
      bobWrites' = bobWrites,
      lastAction' = "save",
    }
  }

  // The rotation's last sync.
  action rotationSync: bool = all {
    rotating == Set(),
    epoch < MAX_EPOCH,
    rotating' = Set(current),
    epoch' = epoch,
    versions' = versions,
    sawEpoch' = sawEpoch,
    sawTop' = sawTop,
    bobWrites' = bobWrites,
    saves' = saves,
    lastAction' = "rotation_sync",
  }

  // Publishes the new epoch, with `removeBob` taking his write access away.
  action activate(removeBob: bool): bool = {
    val seen = rotating.fold(Set(), (_, s) => s)
    all {
      rotating != Set(),
      versions' = versions.union(newest(seen).map(v => {
        id: nextId,
        epoch: epoch + 1,
        version: v.version + 1,
        author: "alice",
        holds: seen.fold(Set(nextId), (h, s) => h.union(s.holds)),
        forged: v.forged,
      })),
      epoch' = epoch + 1,
      rotating' = Set(),
      bobWrites' = (bobWrites and not(removeBob)),
      sawEpoch' = sawEpoch,
      sawTop' = sawTop,
      saves' = saves,
      lastAction' = "activate",
    }
  }

  action step = any {
    nondet who = WRITERS.oneOf()
    open(who),
    nondet who = WRITERS.oneOf()
    save(who),
    rotationSync,
    nondet removeBob = Set(true, false).oneOf()
    activate(removeBob),
  }

  // ── Properties ─────────────────────────────────────────────────────────

  // A save under an earlier key by someone who can still write, which the
  // current epoch does not take into account.
  def missed(v: Version): bool = and {
    v.epoch < epoch,
    mayWrite(v.author),
    not(current.exists(c => c.holds.contains(v.id))),
  }

  // Once someone has opened the vault, no newer save is missing from it,
  // unless the item was edited since the rotation. A missed save at the same
  // height is a concurrent edit, which readers show as a conflict.
  val nothingLeftBehind =
    (Set("open", "restore").contains(lastAction) and rotating == Set()
      and current.size() <= 1)
      implies versions.forall(v => missed(v) implies v.version <= carried)

  // A member who lost access cannot put anything into the current epoch.
  val forgeriesStayOut = current.forall(v => not(v.forged))

  val safety = nothingLeftBehind and forgeriesStayOut

  // Violated, which shows the model reaches what it is about.
  val witnessNoRestore = lastAction != "restore"
}

module leftBehind {
  import leftBehindSpec(RESTORE = true, CHECK_WRITER = true).*
}

module leftBehindWithoutRestore {
  import leftBehindSpec(RESTORE = false, CHECK_WRITER = true).*
}

module leftBehindFromAnyone {
  import leftBehindSpec(RESTORE = true, CHECK_WRITER = false).*
}
