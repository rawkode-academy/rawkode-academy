// -*- mode: Bluespec; -*-
/**
 * Freshness of item versions (`dern_core::view`), name-collision precedence
 * (`VaultView::items`), offline cache fallback (`Engine::open_vault` /
 * `open_cached`), and machine bundle replay protection (`bundle::ReplayGuard`).
 *
 * Run:
 *   quint run specs/rollback.qnt --main=rollback --invariant=safety --max-steps=20 --max-samples=20000
 *   quint verify specs/rollback.qnt --main=rollback --invariant=safety --max-steps=8
 */
module rollback {
  type Role = Writer | Owner

  type ItemRecord = {
    itemId: str,
    name: str,
    role: Role,
    version: int,
    epoch: int,
    digest: int,
    deleted: bool,
  }

  type Mark = { version: int, epoch: int, digest: int }

  type Bundle = { epoch: int, issuedAt: int, digest: int }
  type Guard = { set: bool, epoch: int, issuedAt: int, digest: int, spent: int }

  pure val ITEM_IDS = Set("id1", "id2")
  pure val NAMES = Set("db", "api")
  pure val DIGESTS = Set(1, 2)
  pure val MAX_VERSION = 3
  pure val MAX_EPOCH = 3
  pure val MAX_TIME = 4
  // Longest bundle lifetime: the epoch floor a bundle sets lapses once a
  // bundle is issued more than this after it (`bundle::MAX_TTL`).
  pure val TTL = 2
  // Epochs a guard may advance in all, while its floor is live
  // (`bundle::MAX_EPOCH_ADVANCE`; recovery over time is not modelled).
  pure val MAX_ADVANCE = 1
  pure val NONE: Mark = { version: 0, epoch: 0, digest: 0 }

  var records: Set[ItemRecord]
  var epoch: int
  var seenEpoch: int
  var marks: str -> Mark
  var prevMarks: str -> Mark
  var cachedSnapshot: Set[ItemRecord]
  var cachedEpoch: int
  var lastView: str -> ItemRecord
  var refused: bool
  var bundles: Set[Bundle]
  var guard: Guard
  var prevGuard: Guard

  pure def newer(a: Mark, b: Mark): bool =
    a.version > b.version
      or (a.version == b.version and (a.epoch > b.epoch or (a.epoch == b.epoch and a.digest >= b.digest)))

  pure def latestVersion(rs: Set[ItemRecord]): int =
    rs.fold(0, (m, r) => if (r.version > m) r.version else m)

  pure def bestForItem(rs: Set[ItemRecord], id: str, e: int): ItemRecord =
    val live = rs.filter(r => r.itemId == id and r.epoch == e)
    val top = latestVersion(live)
    val winners = live.filter(r => r.version == top)
    val bestDigest = winners.fold(0, (m, r) => if (r.digest > m) r.digest else m)
    winners.filter(r => r.digest == bestDigest).fold(
      { itemId: id, name: "db", role: Writer, version: 0, epoch: 0, digest: 0, deleted: true },
      (_, r) => r
    )

  pure def itemMissing(rs: Set[ItemRecord], id: str, e: int): bool =
    rs.filter(r => r.itemId == id and r.epoch == e).size() == 0

  pure def rollbackViolation(cand: Mark, m: Mark): bool =
    cand.version < m.version
      or cand.epoch < m.epoch
      or (cand.version == m.version and cand.digest != m.digest and cand.epoch == m.epoch and cand.digest < m.digest)

  // Models `VaultView::items` precedence: Owner-authored items outrank
  // Writer-authored items for the same `name`, breaking ties by lowest `itemId`.
  pure def outranks(a: ItemRecord, b: ItemRecord): bool =
    (a.role == Owner and b.role != Owner)
      or (a.role == b.role and (a.itemId == "id1" or a.itemId == b.itemId))

  pure def viewHasLiveName(view: str -> ItemRecord, nm: str): bool =
    view.keys().exists(id => not(view.get(id).deleted) and view.get(id).name == nm)

  pure def viewHasOwnerForName(view: str -> ItemRecord, nm: str): bool =
    view.keys().exists(id =>
      not(view.get(id).deleted) and view.get(id).name == nm and view.get(id).role == Owner
    )

  pure def winnerForName(view: str -> ItemRecord, nm: str): ItemRecord =
    val matching = view.keys().filter(id => not(view.get(id).deleted) and view.get(id).name == nm)
    val chosenId = matching.fold("", (best, id) =>
      if (best == "" or outranks(view.get(id), view.get(best))) id else best
    )
    view.get(chosenId)

  action init = all {
    nondet d = DIGESTS.oneOf()
    val r0 = { itemId: "id1", name: "db", role: Owner, version: 1, epoch: 1, digest: d, deleted: false }
    all {
      records' = Set(r0),
      epoch' = 1,
      seenEpoch' = 0,
      marks' = ITEM_IDS.mapBy(_ => NONE),
      prevMarks' = ITEM_IDS.mapBy(_ => NONE),
      cachedSnapshot' = Set(),
      cachedEpoch' = 0,
      lastView' = Map(),
      refused' = false,
      bundles' = Set(),
      guard' = { set: false, epoch: 0, issuedAt: 0, digest: 0, spent: 0 },
      prevGuard' = { set: false, epoch: 0, issuedAt: 0, digest: 0, spent: 0 },
    },
  }

  // Honest writer or owner writes the next version of an item under `epoch`.
  action write(id: str, nm: str, role: Role, del: bool): bool = {
    val cur = records.filter(r => r.itemId == id and r.epoch == epoch)
    val v = latestVersion(cur) + 1
    all {
      v <= MAX_VERSION,
      records.filter(r => r.itemId == id).size() < 5,
      nondet d = DIGESTS.oneOf()
      records' = records.union(Set({
        itemId: id,
        name: nm,
        role: role,
        version: v,
        epoch: epoch,
        digest: d,
        deleted: del,
      })),
      epoch' = epoch,
      seenEpoch' = seenEpoch,
      marks' = marks,
      prevMarks' = marks,
      cachedSnapshot' = cachedSnapshot,
      cachedEpoch' = cachedEpoch,
      lastView' = lastView,
      refused' = false,
      bundles' = bundles,
      guard' = guard,
      prevGuard' = guard,
    }
  }

  // Concurrent write at the current version produces a competing digest.
  action race(id: str, nm: str, role: Role): bool = {
    val cur = records.filter(r => r.itemId == id and r.epoch == epoch)
    val v = latestVersion(cur)
    all {
      v >= 1,
      records.filter(r => r.itemId == id).size() < 5,
      nondet d = DIGESTS.oneOf()
      all {
        not(cur.exists(r => r.version == v and r.digest == d)),
        records' = records.union(Set({
          itemId: id,
          name: nm,
          role: role,
          version: v,
          epoch: epoch,
          digest: d,
          deleted: false,
        })),
      },
      epoch' = epoch,
      seenEpoch' = seenEpoch,
      marks' = marks,
      prevMarks' = marks,
      cachedSnapshot' = cachedSnapshot,
      cachedEpoch' = cachedEpoch,
      lastView' = lastView,
      refused' = false,
      bundles' = bundles,
      guard' = guard,
      prevGuard' = guard,
    }
  }

  // Rotation re-encrypts every item into `epoch + 1` at a strictly higher version.
  action rotate = {
    val v1 = latestVersion(records.filter(r => r.itemId == "id1")) + 1
    val v2 = latestVersion(records.filter(r => r.itemId == "id2")) + 1
    all {
      epoch < MAX_EPOCH,
      v1 <= MAX_VERSION,
      v2 <= MAX_VERSION,
      records.filter(r => r.itemId == "id1").size() < 5,
      records.filter(r => r.itemId == "id2").size() < 5,
      nondet d1 = DIGESTS.oneOf()
      nondet d2 = DIGESTS.oneOf()
      val r1 = { itemId: "id1", name: "db", role: Owner, version: v1, epoch: epoch + 1, digest: d1, deleted: false }
      val r2 = { itemId: "id2", name: "api", role: Owner, version: v2, epoch: epoch + 1, digest: d2, deleted: false }
      all {
        records' = records.union(Set(r1, r2)),
        epoch' = epoch + 1,
        seenEpoch' = seenEpoch,
        marks' = marks,
        prevMarks' = marks,
        cachedSnapshot' = cachedSnapshot,
        cachedEpoch' = cachedEpoch,
        lastView' = lastView,
        refused' = false,
        bundles' = bundles,
        guard' = guard,
        prevGuard' = guard,
      },
    }
  }

  // Shared evaluation of `shown` at epoch `e` against current `marks`.
  // When `updateCache` is true (fresh online open), persists cache ONLY after view succeeds.
  action applyView(shown: Set[ItemRecord], e: int, updateCache: bool): bool = {
    val rb1 = if (itemMissing(shown, "id1", e)) false else {
      val b = bestForItem(shown, "id1", e)
      rollbackViolation({ version: b.version, epoch: b.epoch, digest: b.digest }, marks.get("id1"))
    }
    val rb2 = if (itemMissing(shown, "id2", e)) false else {
      val b = bestForItem(shown, "id2", e)
      rollbackViolation({ version: b.version, epoch: b.epoch, digest: b.digest }, marks.get("id2"))
    }
    if (rb1 or rb2) all {
      records' = records,
      epoch' = epoch,
      seenEpoch' = seenEpoch,
      marks' = marks,
      prevMarks' = marks,
      cachedSnapshot' = cachedSnapshot,
      cachedEpoch' = cachedEpoch,
      lastView' = lastView,
      refused' = true,
      bundles' = bundles,
      guard' = guard,
      prevGuard' = guard,
    } else {
      val nextMarks = ITEM_IDS.mapBy(id =>
        if (itemMissing(shown, id, e)) marks.get(id)
        else {
          val b = bestForItem(shown, id, e)
          { version: b.version, epoch: b.epoch, digest: b.digest }
        }
      )
      val nextView = ITEM_IDS.filter(id => not(itemMissing(shown, id, e))).mapBy(id =>
        bestForItem(shown, id, e)
      )
      all {
        records' = records,
        epoch' = epoch,
        seenEpoch' = e,
        marks' = nextMarks,
        prevMarks' = marks,
        cachedSnapshot' = if (updateCache) shown else cachedSnapshot,
        cachedEpoch' = if (updateCache) e else cachedEpoch,
        lastView' = nextView,
        refused' = false,
        bundles' = bundles,
        guard' = guard,
        prevGuard' = guard,
      }
    }
  }

  // Online open: host serves any subset of records per item at any epoch >= seenEpoch.
  action openOnline = {
    nondet s1 = records.filter(r => r.itemId == "id1").powerset().oneOf()
    nondet s2 = records.filter(r => r.itemId == "id2").powerset().oneOf()
    nondet e = seenEpoch.to(epoch).filter(x => x >= 1).oneOf()
    applyView(s1.union(s2), e, true)
  }

  // Offline open: falls back to `cachedSnapshot` at `cachedEpoch`.
  action openOffline = all {
    cachedEpoch >= 1,
    applyView(cachedSnapshot, cachedEpoch, false),
  }

  // Machine bundle issued for some epoch and timestamp. The epoch is the
  // issuer's word, so it may run ahead of the vault's.
  action issueBundle = all {
    nondet e = 1.to(epoch + MAX_ADVANCE + 1).oneOf()
    nondet ts = 1.to(MAX_TIME).oneOf()
    nondet d = DIGESTS.oneOf()
    all {
      bundles' = bundles.union(Set({ epoch: e, issuedAt: ts, digest: d })),
      records' = records,
      epoch' = epoch,
      seenEpoch' = seenEpoch,
      marks' = marks,
      prevMarks' = marks,
      cachedSnapshot' = cachedSnapshot,
      cachedEpoch' = cachedEpoch,
      lastView' = lastView,
      refused' = false,
      guard' = guard,
      prevGuard' = guard,
    },
  }

  // Machine opens a bundle enforcing ReplayGuard `(epoch, issuedAt, digest)`
  // while the floor is live, with the epoch advance rationed; a bundle issued
  // more than TTL after the guard's is not held to its floor.
  action openBundle = {
    nondet b = bundles.oneOf()
    val live = guard.set and b.issuedAt <= guard.issuedAt + TTL
    val reject =
      live and (
        b.epoch < guard.epoch
          or b.epoch - guard.epoch > MAX_ADVANCE - guard.spent
          or (b.epoch == guard.epoch and b.issuedAt < guard.issuedAt)
          or (b.epoch == guard.epoch and b.issuedAt == guard.issuedAt and b.digest != guard.digest)
      )
    all {
      prevGuard' = guard,
      guard' =
        if (reject) guard
        else {
          set: true,
          epoch: b.epoch,
          issuedAt: b.issuedAt,
          digest: b.digest,
          spent: if (live) guard.spent + b.epoch - guard.epoch else guard.spent,
        },
      refused' = reject,
      records' = records,
      epoch' = epoch,
      seenEpoch' = seenEpoch,
      marks' = marks,
      prevMarks' = marks,
      cachedSnapshot' = cachedSnapshot,
      cachedEpoch' = cachedEpoch,
      lastView' = lastView,
      bundles' = bundles,
    }
  }

  action step = any {
    nondet id = ITEM_IDS.oneOf()
    nondet nm = NAMES.oneOf()
    nondet role = Set(Writer, Owner).oneOf()
    nondet del = Set(true, false).oneOf()
    write(id, nm, role, del),
    nondet id = ITEM_IDS.oneOf()
    nondet nm = NAMES.oneOf()
    nondet role = Set(Writer, Owner).oneOf()
    race(id, nm, role),
    rotate,
    openOnline,
    openOffline,
    issueBundle,
    openBundle,
  }

  // ── Safety Properties ──────────────────────────────────────────────────

  // Accepted item high-water marks never go backwards (online or offline).
  val monotone =
    ITEM_IDS.forall(id => newer(marks.get(id), prevMarks.get(id)))

  // Every accepted item mark corresponds to a real record written to the vault.
  val acceptedExists =
    ITEM_IDS.forall(id =>
      marks.get(id) == NONE
        or records.exists(r =>
          r.itemId == id
            and r.version == marks.get(id).version
            and r.epoch == marks.get(id).epoch
            and r.digest == marks.get(id).digest
        )
    )

  // A non-owner Writer can never shadow an Owner-authored item of the same name.
  val ownerBeatsWriterShadowing =
    NAMES.forall(nm =>
      if (viewHasLiveName(lastView, nm) and viewHasOwnerForName(lastView, nm))
        winnerForName(lastView, nm).role == Owner
      else true
    )

  // ReplayGuard `(epoch, issuedAt, digest)` never goes backwards or swaps
  // digests at the same `(epoch, issuedAt)`, except that a bundle issued
  // more than TTL after the guard's may lower the epoch it lapsed.
  val bundleGuardMonotone =
    not(prevGuard.set)
      or guard.issuedAt > prevGuard.issuedAt + TTL
      or guard.epoch > prevGuard.epoch
      or (guard.epoch == prevGuard.epoch and guard.issuedAt > prevGuard.issuedAt)
      or (guard.epoch == prevGuard.epoch and guard.issuedAt == prevGuard.issuedAt and guard.digest == prevGuard.digest)

  // While the floor is live, the guard's epoch advances no further than the
  // allowance it spends, and it never spends more than MAX_ADVANCE.
  val bundleAdvanceRationed =
    guard.spent <= MAX_ADVANCE
      and (
        not(prevGuard.set)
          or guard.issuedAt > prevGuard.issuedAt + TTL
          or guard.epoch - prevGuard.epoch <= guard.spent - prevGuard.spent
      )

  val bundleAcceptedExists =
    not(guard.set) or bundles.exists(b =>
      b.epoch == guard.epoch and b.issuedAt == guard.issuedAt and b.digest == guard.digest
    )

  val safety = and {
    monotone,
    acceptedExists,
    ownerBeatsWriterShadowing,
    bundleGuardMonotone,
    bundleAdvanceRationed,
    bundleAcceptedExists,
  }

  // Reachability witnesses (expected to FAIL):
  val witnessNoProgress =
    marks.get("id1").version < 3 or seenEpoch < 2 or cachedEpoch < 1
  val witnessBundleNoProgress = guard.epoch < 2
  val witnessBundleNoLapse = not(prevGuard.set and guard.epoch < prevGuard.epoch)
}
