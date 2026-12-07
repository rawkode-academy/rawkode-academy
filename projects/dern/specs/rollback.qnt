// -*- mode: Bluespec; -*-
/**
 * Freshness of item versions against a malicious host (`kist_core::view`).
 *
 * Writers append versions of one item; concurrent writers can produce two
 * different records with the same version; rotation re-encrypts into a new
 * epoch at the next version. The host serves any subset of what exists, and
 * any epoch at or above the one this device already accepted (older heads
 * are refused by the membership log check). The device keeps a high-water
 * mark (version, epoch, digest) and applies `view::build`'s rules:
 *
 *  - only records under the current epoch are live;
 *  - the live winner is the highest (version, digest);
 *  - a winner older than the mark, or a different record at the mark's
 *    version that is neither in a newer epoch nor a higher digest, is a
 *    rollback and the whole view is refused;
 *  - a missing item is only a warning: the mark stays.
 *
 * Property: what the device accepts only ever moves forward.
 *
 * Run:
 *   quint run specs/rollback.qnt --main=rollback --invariant=safety --max-steps=20 --max-samples=20000
 */
module rollback {
  type ItemRecord = { version: int, epoch: int, digest: int }
  type Mark = ItemRecord

  pure val DIGESTS = Set(1, 2, 3)
  pure val MAX_VERSION = 5
  pure val NONE: Mark = { version: 0, epoch: 0, digest: 0 }

  var records: Set[ItemRecord]
  var epoch: int        // newest epoch that exists
  var seenEpoch: int    // newest epoch this device accepted
  var mark: Mark
  var prevMark: Mark
  var refused: bool

  pure def newer(a: Mark, b: Mark): bool =
    a.version > b.version or (a.version == b.version and (a.epoch > b.epoch or (a.epoch == b.epoch and a.digest >= b.digest)))

  def latest(rs: Set[ItemRecord]): int = rs.fold(0, (m, r) => if (r.version > m) r.version else m)

  action init = all {
    nondet d = DIGESTS.oneOf()
    records' = Set({ version: 1, epoch: 1, digest: d }),
    epoch' = 1,
    seenEpoch' = 0,
    mark' = NONE,
    prevMark' = NONE,
    refused' = false,
  }

  // An honest writer adds the next version under the current epoch. Two
  // writers racing produce the same version with different digests.
  action write = all {
    val v = latest(records.filter(r => r.epoch == epoch)) + 1
    all {
      v <= MAX_VERSION,
      nondet d = DIGESTS.oneOf()
      records' = records.union(Set({ version: v, epoch: epoch, digest: d })),
    },
    epoch' = epoch, seenEpoch' = seenEpoch, mark' = mark, prevMark' = mark, refused' = false,
  }

  action race = all {
    val cur = records.filter(r => r.epoch == epoch)
    val v = latest(cur)
    nondet d = DIGESTS.oneOf()
    records' = records.union(Set({ version: v, epoch: epoch, digest: d })),
    epoch' = epoch, seenEpoch' = seenEpoch, mark' = mark, prevMark' = mark, refused' = false,
  }

  // Rotation re-encrypts the item into a new epoch at the next version.
  action rotate = all {
    val v = latest(records) + 1
    all {
      v <= MAX_VERSION,
      nondet d = DIGESTS.oneOf()
      records' = records.union(Set({ version: v, epoch: epoch + 1, digest: d })),
    },
    epoch' = epoch + 1, seenEpoch' = seenEpoch, mark' = mark, prevMark' = mark, refused' = false,
  }

  // The device opens the vault; the host picks what to show.
  action open = {
    nondet shown = records.powerset().oneOf()
    nondet e = seenEpoch.to(epoch).filter(x => x >= 1).oneOf()
    val live = shown.filter(r => r.epoch == e)
    val top = latest(live)
    val winners = live.filter(r => r.version == top)
    val best = winners.fold(0, (m, r) => if (r.digest > m) r.digest else m)
    val cand: Mark = { version: top, epoch: e, digest: best }
    val missing = live.size() == 0
    val older = cand.version < mark.version
    val replaced = cand.version == mark.version and cand.digest != mark.digest
      and cand.epoch <= mark.epoch and cand.digest < mark.digest
    if (missing)
      all { records' = records, epoch' = epoch, seenEpoch' = e, mark' = mark, prevMark' = mark, refused' = false }
    else if (older or replaced)
      all { records' = records, epoch' = epoch, seenEpoch' = seenEpoch, mark' = mark, prevMark' = mark, refused' = true }
    else
      all { records' = records, epoch' = epoch, seenEpoch' = e, mark' = cand, prevMark' = mark, refused' = false }
  }

  action step = any { write, race, rotate, open }

  // Accepted state never goes backwards.
  val monotone = newer(mark, prevMark)

  // The accepted record exists: the host cannot make the device accept
  // something nobody wrote.
  val acceptedExists = mark == NONE or records.exists(r => r.version == mark.version and r.epoch == mark.epoch and r.digest == mark.digest)

  // A device that accepted the newest version is never shown an older one
  // without noticing.
  val safety = monotone and acceptedExists

  // Reachability witness, expected to FAIL: devices do accept new versions
  // and new epochs, so the safety result is not vacuous.
  val witnessNoProgress = mark.version < 3 or mark.epoch < 2
}
