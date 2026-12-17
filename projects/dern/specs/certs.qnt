// -*- mode: Bluespec; -*-
/**
 * Which devices count for an account (`dern_core::cert::VerifiedAccount`),
 * now that enrolled devices vouch for new devices without a recovery credential,
 * root keys can rotate via `RootRotationRecord`, certificates are ordered
 * (first-valid-wins on duplicate `device_id`), offline `verify_chain` sees
 * no revocations unless given a CRL, and a PDS may withhold revocations
 * that the verifier already cached in `remembered`.
 *
 * Run:
 *   quint run specs/certs.qnt --main=certs --invariant=safety --max-steps=10 --max-samples=20000
 *   quint verify specs/certs.qnt --main=certs --invariant=safety --max-steps=8
 */
module certsSpec {
  // Whether revoking an issuer revokes what it vouched for, as Dern does.
  const CASCADE: bool

  pure val INITIAL_ROOT = "root1"
  pure val NEXT_ROOT = "root2"
  pure val HONEST_ROOTS = Set("root1", "root2")
  pure val ATTACKER_ROOTS = Set("malloryRoot")
  pure val DEVICES = Set("laptop", "phone", "tablet", "ci", "mallory1", "mallory2")
  pure val HONEST = Set("laptop", "phone", "tablet", "ci")
  pure val ATTACKER = Set("mallory1", "mallory2")
  pure val MACHINES = Set("ci", "mallory2")
  pure val MAX_CERTS = 8
  pure val MAX_ROTS = 3

  type DeviceKind = Full | Machine

  type Cert = {
    dev: str,
    issuer: str,
    // Root the certificate was issued under. Legacy certificates without a
    // `rootKey` field are bound by time instead (signed at or after the
    // current root record's `created_at`), which for an honest issuer is the
    // same as being issued under the current root, so they are modelled the
    // same way.
    boundRoot: str,
    key: int,
    kind: DeviceKind,
    sigOk: bool,
  }

  type Resolved = {
    dev: str,
    issuer: str,
    key: int,
    kind: DeviceKind,
  }

  type RootRot = {
    oldRoot: str,
    newRoot: str,
    sigOk: bool,
  }

  var certs: List[Cert]
  var publishedRevoked: Set[str]
  var pdsVisibleRevoked: Set[str]
  var remembered: Set[str]
  var stolen: Set[str]
  var rootRots: List[RootRot]
  var currentHonestRoot: str
  var pinnedRoot: str

  pure def kindOf(d: str): DeviceKind =
    if (MACHINES.contains(d)) Machine else Full

  pure def full(d: str): bool = not(MACHINES.contains(d))

  pure def certLen(xs: List[Cert]): int =
    xs.foldl(0, (n, _) => n + 1)

  pure def rotLen(xs: List[RootRot]): int =
    xs.foldl(0, (n, _) => n + 1)

  // Follows valid signed RootRotationRecords from `pinned`.
  pure def resolveRoot(pinned: str, rots: List[RootRot]): str =
    rots.foldl(pinned, (cur, r) =>
      if (r.sigOk and r.oldRoot == cur) r.newRoot else cur
    )

  // One round of `cert::reachable`: processes `cs` in list order; the first
  // valid certificate for each `dev` whose issuer is anchored wins.
  pure def stepReachable(
    cs: List[Cert],
    root: str,
    rv: Set[str],
    found: str -> Resolved
  ): str -> Resolved =
    cs.foldl(found, (acc, c) =>
      if (acc.keys().contains(c.dev) or rv.contains(c.dev) or not(c.sigOk)) acc
      else if (c.issuer == root)
        acc.put(c.dev, { dev: c.dev, issuer: c.issuer, key: c.key, kind: c.kind })
      else if (c.issuer != c.dev and c.boundRoot == root and found.keys().contains(c.issuer))
        if (found.get(c.issuer).kind == Full)
          acc.put(c.dev, { dev: c.dev, issuer: c.issuer, key: c.key, kind: c.kind })
        else
          acc
      else
        acc
    )

  pure def reachableMap(cs: List[Cert], root: str, rv: Set[str]): str -> Resolved =
    1.to(DEVICES.size()).fold(Map(), (acc, _) => stepReachable(cs, root, rv, acc))

  // Devices that count. Without CASCADE, revoked issuers still count as issuers.
  pure def counting(cs: List[Cert], root: str, rv: Set[str]): Set[str] =
    val issuerRevoked = if (CASCADE) rv else Set()
    val found = reachableMap(cs, root, issuerRevoked)
    found.keys().filter(d => not(rv.contains(d)))

  // Models `cert::verify_chain` (offline with `crl = Set()`, or with a CRL).
  // Refuses if `chain` bound `leaf.dev` to a conflicting key or kind first.
  pure def verifyChain(root: str, chain: List[Cert], leaf: Cert, crl: Set[str]): bool = {
    val allCerts = chain.append(leaf)
    val found = reachableMap(allCerts, root, if (CASCADE) crl else Set())
    if (crl.contains(leaf.dev) or not(found.keys().contains(leaf.dev))) false
    else
      found.get(leaf.dev).key == leaf.key
        and found.get(leaf.dev).kind == leaf.kind
  }

  val activeRoot = resolveRoot(pinnedRoot, rootRots)
  val effectiveRevoked = remembered.union(pdsVisibleRevoked)
  val resolved = reachableMap(certs, activeRoot, if (CASCADE) effectiveRevoked else Set())
  val counts = counting(certs, activeRoot, effectiveRevoked)

  action init = all {
    certs' = List({ dev: "laptop", issuer: INITIAL_ROOT, boundRoot: INITIAL_ROOT, key: 1, kind: Full, sigOk: true }),
    publishedRevoked' = Set(),
    pdsVisibleRevoked' = Set(),
    remembered' = Set(),
    stolen' = Set(),
    rootRots' = List(),
    currentHonestRoot' = INITIAL_ROOT,
    pinnedRoot' = INITIAL_ROOT,
  }

  // The owner enrols an honest device from an un-stolen full device that
  // counts, or with the current root key.
  action enrol = all {
    certLen(certs) < MAX_CERTS,
    nondet issuer = counts.filter(d =>
      resolved.keys().contains(d) and resolved.get(d).kind == Full
    ).union(Set(currentHonestRoot)).oneOf()
    nondet dev = HONEST.oneOf()
    all {
      not(stolen.contains(issuer)),
      certs' = certs.append({
        dev: dev,
        issuer: issuer,
        boundRoot: currentHonestRoot,
        key: 1,
        kind: kindOf(dev),
        sigOk: true,
      }),
      publishedRevoked' = publishedRevoked,
      pdsVisibleRevoked' = pdsVisibleRevoked,
      remembered' = remembered,
      stolen' = stolen,
      rootRots' = rootRots,
      currentHonestRoot' = currentHonestRoot,
      pinnedRoot' = pinnedRoot,
    },
  }

  // The attacker steals an honest device that currently counts.
  action steal = all {
    nondet d = HONEST.oneOf()
    all {
      counts.contains(d),
      stolen' = stolen.union(Set(d)),
      certs' = certs,
      publishedRevoked' = publishedRevoked,
      pdsVisibleRevoked' = pdsVisibleRevoked,
      remembered' = remembered,
      rootRots' = rootRots,
      currentHonestRoot' = currentHonestRoot,
      pinnedRoot' = pinnedRoot,
    },
  }

  // Attacker vouches with a stolen/attacker key (or appends/prepends a
  // forged or duplicate cert for any device, e.g. conflicting key or kind).
  action forge = all {
    certLen(certs) < MAX_CERTS,
    nondet issuer = stolen.union(ATTACKER).union(Set(currentHonestRoot)).oneOf()
    nondet dev = DEVICES.oneOf()
    nondet k = Set(1, 2).oneOf()
    nondet kd = Set(Full, Machine).oneOf()
    nondet atFront = Set(true, false).oneOf()
    nondet br = HONEST_ROOTS.union(ATTACKER_ROOTS).oneOf()
    val sig = stolen.union(ATTACKER).contains(issuer)
    val c = { dev: dev, issuer: issuer, boundRoot: br, key: k, kind: kd, sigOk: sig }
    all {
      certs' = if (atFront) certs.foldl(List(c), (acc, x) => acc.append(x)) else certs.append(c),
      publishedRevoked' = publishedRevoked,
      pdsVisibleRevoked' = pdsVisibleRevoked,
      remembered' = remembered,
      stolen' = stolen,
      rootRots' = rootRots,
      currentHonestRoot' = currentHonestRoot,
      pinnedRoot' = pinnedRoot,
    },
  }

  // The owner revokes a device with the current honest root key.
  action revoke = all {
    nondet d = DEVICES.oneOf()
    all {
      publishedRevoked' = publishedRevoked.union(Set(d)),
      pdsVisibleRevoked' = pdsVisibleRevoked.union(Set(d)),
      certs' = certs,
      remembered' = remembered,
      stolen' = stolen,
      rootRots' = rootRots,
      currentHonestRoot' = currentHonestRoot,
      pinnedRoot' = pinnedRoot,
    },
  }

  // A malicious PDS withholds any subset of published revocations.
  action pdsWithhold = all {
    nondet visible = publishedRevoked.powerset().oneOf()
    all {
      pdsVisibleRevoked' = visible,
      certs' = certs,
      publishedRevoked' = publishedRevoked,
      remembered' = remembered,
      stolen' = stolen,
      rootRots' = rootRots,
      currentHonestRoot' = currentHonestRoot,
      pinnedRoot' = pinnedRoot,
    },
  }

  // The verifier syncs online, remembering all seen revocations and updating
  // its pinned root when a valid RootRotationRecord chain transitions it.
  action verifierSync = all {
    remembered' = remembered.union(pdsVisibleRevoked),
    pinnedRoot' = activeRoot,
    certs' = certs,
    publishedRevoked' = publishedRevoked,
    pdsVisibleRevoked' = pdsVisibleRevoked,
    stolen' = stolen,
    rootRots' = rootRots,
    currentHonestRoot' = currentHonestRoot,
  }

  // The owner publishes a signed RootRotationRecord from root1 -> root2
  // and re-certifies honest unrevoked devices under the new root.
  action rotateRoot = all {
    currentHonestRoot == INITIAL_ROOT,
    rotLen(rootRots) < MAX_ROTS,
    certLen(certs) < MAX_CERTS,
    rootRots' = rootRots.append({ oldRoot: INITIAL_ROOT, newRoot: NEXT_ROOT, sigOk: true }),
    currentHonestRoot' = NEXT_ROOT,
    certs' = certs.append({ dev: "laptop", issuer: NEXT_ROOT, boundRoot: NEXT_ROOT, key: 1, kind: Full, sigOk: true }),
    publishedRevoked' = publishedRevoked,
    pdsVisibleRevoked' = pdsVisibleRevoked,
    remembered' = remembered,
    stolen' = stolen,
    pinnedRoot' = pinnedRoot,
  }

  // An attacker attempts to inject a forged RootRotationRecord.
  action forgeRootRotation = all {
    rotLen(rootRots) < MAX_ROTS,
    nondet oldR = HONEST_ROOTS.oneOf()
    nondet newR = ATTACKER_ROOTS.oneOf()
    all {
      rootRots' = rootRots.append({ oldRoot: oldR, newRoot: newR, sigOk: false }),
      certs' = certs,
      publishedRevoked' = publishedRevoked,
      pdsVisibleRevoked' = pdsVisibleRevoked,
      remembered' = remembered,
      stolen' = stolen,
      currentHonestRoot' = currentHonestRoot,
      pinnedRoot' = pinnedRoot,
    },
  }

  action step = any {
    enrol,
    steal,
    forge,
    revoke,
    pdsWithhold,
    verifierSync,
    rotateRoot,
    forgeRootRotation,
  }

  // ── Safety Properties ──────────────────────────────────────────────────

  // A revoked device (seen now or remembered locally) never counts.
  val revokedNeverCounts = effectiveRevoked.forall(d => not(counts.contains(d)))

  // Once every stolen device's revocation has been observed (either currently
  // visible or previously cached in `remembered`), no attacker device counts.
  val theftContained =
    stolen.subseteq(effectiveRevoked) implies ATTACKER.forall(d => not(counts.contains(d)))

  // Once stolen devices are revoked, honest un-stolen devices with a clean
  // chain under the active root keep counting regardless of duplicate/forged certs.
  val honestUnaffected =
    stolen.subseteq(effectiveRevoked) implies {
      val clean = certs.foldl(List(), (acc, c) =>
        if (c.issuer == activeRoot or not(stolen.union(ATTACKER).contains(c.issuer)))
          acc.append(c)
        else
          acc
      )
      counting(clean, activeRoot, effectiveRevoked)
        .filter(d => HONEST.contains(d) and not(stolen.contains(d)))
        .forall(d => counts.contains(d))
    }

  // Forged RootRotationRecords never move the active or pinned root outside
  // the owner's honest root keys.
  val rootPinIntegrity =
    HONEST_ROOTS.contains(activeRoot) and HONEST_ROOTS.contains(pinnedRoot)

  // First-valid-wins duplicate resolution: `verifyChain` rejects a leaf whose
  // key conflicts with an earlier valid certificate for the same device_id.
  val duplicateKeyMismatchRejected =
    val hasPhone = resolved.keys().contains("phone")
    val conflict =
      if (hasPhone) resolved.get("phone").key == 2
      else false
    val leafIssuer =
      if (hasPhone) resolved.get("phone").issuer
      else activeRoot
    val leaf = { dev: "phone", issuer: leafIssuer, boundRoot: activeRoot, key: 1, kind: Full, sigOk: true }
    conflict implies not(verifyChain(activeRoot, certs, leaf, effectiveRevoked))

  // A SignedCrl carrying `effectiveRevoked` prevents offline `verifyChain`
  // from accepting any revoked device or anything it vouched for.
  val crlStopsRevokedDevices =
    effectiveRevoked.forall(d => {
      val c = { dev: d, issuer: activeRoot, boundRoot: activeRoot, key: 1, kind: kindOf(d), sigOk: true }
      not(verifyChain(activeRoot, certs, c, effectiveRevoked))
    })

  val safety = and {
    revokedNeverCounts,
    theftContained,
    honestUnaffected,
    rootPinIntegrity,
    duplicateKeyMismatchRejected,
    crlStopsRevokedDevices,
  }

  // ── Non-vacuity Witnesses (expected to FAIL) ───────────────────────────

  // Reachability witness: a device two vouches from the root comes to count.
  val noDeepChain = not(
    certs.foldl(false, (found, c) =>
      found or (
        counts.contains(c.dev)
        and c.issuer != activeRoot
        and certs.foldl(false, (pFound, p) =>
          pFound or (p.dev == c.issuer and p.issuer != activeRoot and counts.contains(p.dev))
        )
      )
    )
  )

  // Reachability witness: offline `verifyChain(..., crl = Set())` is blind to
  // revocations, demonstrating why short TTLs and SignedCrls are required.
  val witnessVerifyChainBlindWithoutCrl =
    effectiveRevoked.forall(d => {
      val probe = { dev: d, issuer: activeRoot, boundRoot: activeRoot, key: 1, kind: kindOf(d), sigOk: true }
      not(verifyChain(activeRoot, certs, probe, Set()))
    })

  // Reachability witness: root rotation transitions from root1 to root2.
  val witnessNoRootRotation = activeRoot == INITIAL_ROOT
}

module certs {
  import certsSpec(CASCADE = true).*
}

module certsWithoutCascade {
  import certsSpec(CASCADE = false).*
}
