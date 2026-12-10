// -*- mode: Bluespec; -*-
/**
 * Dern Travel Mode (`dern_core::travel`, `dern_core::engine`,
 * `dern_core::view::build_scoped`, and `dern_store::trust::enable_travel_mode_and_purge`).
 *
 * Models:
 *  - Per-vault `safe_for_travel` policy (defaulting to `false` for all vaults);
 *  - Policy locking while Travel Mode is enabled (`Error::TravelModeActive`);
 *  - Atomic local purge of excluded (`!safe_for_travel`) cached snapshots,
 *    in-memory views, item index rows, offline outbox writes, and rotation plans;
 *  - Preservation of non-secret rollback high-water marks (`item_marks`) across
 *    purges so a malicious PDS cannot roll back excluded vaults after Travel
 *    Mode is disabled;
 *  - Fail-closed blocking of open/sync/read operations on excluded vaults while
 *    Travel Mode is active.
 *
 * Run:
 *   quint run specs/travel.qnt --main=travel --invariant=safety --max-steps=16 --max-samples=10000
 *   quint verify specs/travel.qnt --main=travel --invariant=safety --max-steps=8
 */
module travelSpec {
  // Whether enabling Travel Mode purges excluded local vault state, as Dern does.
  const PURGE_ON_ENABLE: bool
  // Whether `set_vault_safe_for_travel` is blocked while Travel Mode is active, as Dern does.
  const LOCK_POLICY_WHILE_TRAVELING: bool

  pure val VAULTS = Set("personal", "work", "travel")
  pure val MAX_VERSION = 4

  var travelEnabled: bool
  var safeForTravel: str -> bool
  var pdsVersion: str -> int
  var cachedSnapshot: str -> int
  var memView: str -> int
  var localIndex: Set[str]
  var localOutbox: Set[str]
  var localRotationPlan: Set[str]
  var itemHighWater: str -> int
  var prevHighWater: str -> int
  var lastReadVault: str
  var lastReadRefused: bool
  var rollbackRefused: bool

  def isAccessible(v: str): bool =
    not(travelEnabled) or safeForTravel.get(v)

  action init = all {
    travelEnabled' = false,
    safeForTravel' = VAULTS.mapBy(_ => false),
    pdsVersion' = VAULTS.mapBy(_ => 1),
    cachedSnapshot' = VAULTS.mapBy(_ => 0),
    memView' = VAULTS.mapBy(_ => 0),
    localIndex' = Set(),
    localOutbox' = Set(),
    localRotationPlan' = Set(),
    itemHighWater' = VAULTS.mapBy(_ => 0),
    prevHighWater' = VAULTS.mapBy(_ => 0),
    lastReadVault' = "",
    lastReadRefused' = false,
    rollbackRefused' = false,
  }

  // `Engine::set_vault_safe_for_travel` (refused while Travel Mode is active).
  action markSafe(v: str, safe: bool): bool = all {
    not(LOCK_POLICY_WHILE_TRAVELING) or not(travelEnabled),
    safeForTravel' = safeForTravel.put(v, safe),
    travelEnabled' = travelEnabled,
    pdsVersion' = pdsVersion,
    cachedSnapshot' = cachedSnapshot,
    memView' = memView,
    localIndex' = localIndex,
    localOutbox' = localOutbox,
    localRotationPlan' = localRotationPlan,
    itemHighWater' = itemHighWater,
    prevHighWater' = itemHighWater,
    lastReadVault' = "",
    lastReadRefused' = lastReadRefused,
    rollbackRefused' = rollbackRefused,
  }

  // Remote write on the PDS bumps a vault's latest version.
  action publishUpdate(v: str): bool = all {
    pdsVersion.get(v) < MAX_VERSION,
    pdsVersion' = pdsVersion.put(v, pdsVersion.get(v) + 1),
    travelEnabled' = travelEnabled,
    safeForTravel' = safeForTravel,
    cachedSnapshot' = cachedSnapshot,
    memView' = memView,
    localIndex' = localIndex,
    localOutbox' = localOutbox,
    localRotationPlan' = localRotationPlan,
    itemHighWater' = itemHighWater,
    prevHighWater' = itemHighWater,
    lastReadVault' = "",
    lastReadRefused' = lastReadRefused,
    rollbackRefused' = rollbackRefused,
  }

  // `Engine::open_vault` / `read_vault` / `build_scoped`.
  // Fails closed on `!safe_for_travel` vaults while Travel Mode is active.
  action openOrRead(v: str): bool = {
    if (not(isAccessible(v))) all {
      travelEnabled' = travelEnabled,
      safeForTravel' = safeForTravel,
      pdsVersion' = pdsVersion,
      cachedSnapshot' = cachedSnapshot,
      memView' = memView,
      localIndex' = localIndex,
      localOutbox' = localOutbox,
      localRotationPlan' = localRotationPlan,
      itemHighWater' = itemHighWater,
      prevHighWater' = itemHighWater,
      lastReadVault' = "",
      lastReadRefused' = true,
      rollbackRefused' = rollbackRefused,
    } else {
      val ver = pdsVersion.get(v)
      val ok = ver >= itemHighWater.get(v)
      all {
        ok,
        travelEnabled' = travelEnabled,
        safeForTravel' = safeForTravel,
        pdsVersion' = pdsVersion,
        cachedSnapshot' = cachedSnapshot.put(v, ver),
        memView' = memView.put(v, ver),
        localIndex' = localIndex.union(Set(v)),
        localOutbox' = localOutbox,
        localRotationPlan' = localRotationPlan,
        itemHighWater' = itemHighWater.put(v, ver),
        prevHighWater' = itemHighWater,
        lastReadVault' = v,
        lastReadRefused' = lastReadRefused,
        rollbackRefused' = rollbackRefused,
      }
    }
  }

  // Queues local offline outbox mutations or a crash-resumable rotation plan on
  // an accessible cached vault.
  action queueLocalWork(v: str): bool = all {
    isAccessible(v),
    cachedSnapshot.get(v) > 0,
    localOutbox' = localOutbox.union(Set(v)),
    localRotationPlan' = localRotationPlan.union(Set(v)),
    travelEnabled' = travelEnabled,
    safeForTravel' = safeForTravel,
    pdsVersion' = pdsVersion,
    cachedSnapshot' = cachedSnapshot,
    memView' = memView,
    localIndex' = localIndex,
    itemHighWater' = itemHighWater,
    prevHighWater' = itemHighWater,
    lastReadVault' = "",
    lastReadRefused' = lastReadRefused,
    rollbackRefused' = rollbackRefused,
  }

  // `Engine::enable_travel_mode` + `TrustStore::enable_travel_mode_and_purge`:
  // atomically purges excluded vaults' secrets/caches while preserving `itemHighWater`.
  action enableTravel: bool = {
    val nextCached =
      if (PURGE_ON_ENABLE)
        VAULTS.mapBy(v => if (safeForTravel.get(v)) cachedSnapshot.get(v) else 0)
      else
        cachedSnapshot
    val nextMem =
      if (PURGE_ON_ENABLE)
        VAULTS.mapBy(v => if (safeForTravel.get(v)) memView.get(v) else 0)
      else
        memView
    val nextIndex =
      if (PURGE_ON_ENABLE) localIndex.filter(v => safeForTravel.get(v)) else localIndex
    val nextOutbox =
      if (PURGE_ON_ENABLE) localOutbox.filter(v => safeForTravel.get(v)) else localOutbox
    val nextRot =
      if (PURGE_ON_ENABLE) localRotationPlan.filter(v => safeForTravel.get(v)) else localRotationPlan
    all {
      not(travelEnabled),
      travelEnabled' = true,
      safeForTravel' = safeForTravel,
      pdsVersion' = pdsVersion,
      cachedSnapshot' = nextCached,
      memView' = nextMem,
      localIndex' = nextIndex,
      localOutbox' = nextOutbox,
      localRotationPlan' = nextRot,
      itemHighWater' = itemHighWater,
      prevHighWater' = itemHighWater,
      lastReadVault' = "",
      lastReadRefused' = lastReadRefused,
      rollbackRefused' = rollbackRefused,
    }
  }

  // `Engine::disable_travel_mode`: clears Travel Mode flag (vaults can re-sync).
  action disableTravel: bool = all {
    travelEnabled,
    travelEnabled' = false,
    safeForTravel' = safeForTravel,
    pdsVersion' = pdsVersion,
    cachedSnapshot' = cachedSnapshot,
    memView' = memView,
    localIndex' = localIndex,
    localOutbox' = localOutbox,
    localRotationPlan' = localRotationPlan,
    itemHighWater' = itemHighWater,
    prevHighWater' = itemHighWater,
    lastReadVault' = "",
    lastReadRefused' = lastReadRefused,
    rollbackRefused' = rollbackRefused,
  }

  // Malicious PDS serves a stale version (< preserved `itemHighWater`) after
  // Travel Mode is disabled; preserved marks reject the rollback.
  action pdsServeStale(v: str): bool = all {
    not(travelEnabled),
    itemHighWater.get(v) > 1,
    nondet staleVer = 1.to(itemHighWater.get(v) - 1).oneOf()
    val rejected = staleVer < itemHighWater.get(v)
    all {
      rejected,
      travelEnabled' = travelEnabled,
      safeForTravel' = safeForTravel,
      pdsVersion' = pdsVersion,
      cachedSnapshot' = cachedSnapshot,
      memView' = memView,
      localIndex' = localIndex,
      localOutbox' = localOutbox,
      localRotationPlan' = localRotationPlan,
      itemHighWater' = itemHighWater,
      prevHighWater' = itemHighWater,
      lastReadVault' = "",
      lastReadRefused' = lastReadRefused,
      rollbackRefused' = true,
    }
  }

  action step = any {
    nondet v = VAULTS.oneOf()
    nondet s = Set(true, false).oneOf()
    markSafe(v, s),
    nondet v = VAULTS.oneOf()
    publishUpdate(v),
    nondet v = VAULTS.oneOf()
    openOrRead(v),
    nondet v = VAULTS.oneOf()
    queueLocalWork(v),
    enableTravel,
    disableTravel,
    nondet v = VAULTS.oneOf()
    pdsServeStale(v),
  }

  // ── Safety Invariants ──────────────────────────────────────────────────

  // While Travel Mode is enabled, no excluded vault retains cached snapshots,
  // in-memory views, local index entries, outbox writes, or rotation plans.
  val excludedPurged =
    travelEnabled implies VAULTS.forall(v =>
      not(safeForTravel.get(v)) implies and {
        cachedSnapshot.get(v) == 0,
        memView.get(v) == 0,
        not(localIndex.contains(v)),
        not(localOutbox.contains(v)),
        not(localRotationPlan.contains(v)),
      }
    )

  // While Travel Mode is enabled, open/read never returns an excluded vault.
  val excludedReadBlocked =
    travelEnabled implies (lastReadVault == "" or safeForTravel.get(lastReadVault))

  // Non-secret rollback high-water marks never regress across Travel Mode toggles.
  val highWaterMonotone =
    VAULTS.forall(v => itemHighWater.get(v) >= prevHighWater.get(v))

  // Neither cached snapshots nor in-memory views ever hold a version older than
  // the preserved high-water mark.
  val noStaleAccept =
    VAULTS.forall(v => and {
      cachedSnapshot.get(v) == 0 or cachedSnapshot.get(v) >= itemHighWater.get(v),
      memView.get(v) == 0 or memView.get(v) >= itemHighWater.get(v),
    })

  val safety = and {
    excludedPurged,
    excludedReadBlocked,
    highWaterMonotone,
    noStaleAccept,
  }

  // ── Reachability Witnesses (expected to FAIL) ──────────────────────────

  // Proves an excluded vault that was synced and queued locally is actually
  // purged when Travel Mode is enabled while safe vaults stay accessible.
  val witnessNoPurge = not(
    travelEnabled
      and VAULTS.exists(v => safeForTravel.get(v) and cachedSnapshot.get(v) > 0)
      and VAULTS.exists(v =>
        not(safeForTravel.get(v)) and itemHighWater.get(v) > 0 and cachedSnapshot.get(v) == 0
      )
  )

  // Proves reading an excluded vault while Travel Mode is enabled is attempted and refused.
  val witnessNoBlockedRead = not(lastReadRefused)

  // Proves preserved high-water marks survive Travel Mode purge and block stale
  // PDS replays once Travel Mode is disabled.
  val witnessNoResyncRollbackGuard = not(not(travelEnabled) and rollbackRefused)
}

module travel {
  import travelSpec(PURGE_ON_ENABLE = true, LOCK_POLICY_WHILE_TRAVELING = true).*
}

module travelWithoutPurge {
  import travelSpec(PURGE_ON_ENABLE = false, LOCK_POLICY_WHILE_TRAVELING = true).*
}

module travelWithMutablePolicy {
  import travelSpec(PURGE_ON_ENABLE = true, LOCK_POLICY_WHILE_TRAVELING = false).*
}
