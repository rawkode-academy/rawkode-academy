// -*- mode: Bluespec; -*-
/**
 * Which devices count for an account (`dern_core::cert::VerifiedAccount`),
 * now that enrolled devices vouch for new devices without the recovery kit.
 *
 * The root key certifies devices and is the only key that revokes. A full
 * device that counts can vouch for another device; a machine cannot. An
 * attacker steals devices and holds keys of its own. With a stolen device it
 * signs vouches whenever it likes, before or after the theft is noticed,
 * since a signature carries no trustworthy time. The owner revokes devices
 * with the root key at any point.
 *
 * The verifier's rule: a device counts if it is unrevoked and either the
 * root certified it or a full device that counts vouched for it (not
 * itself). So revoking a device cuts off everything below it.
 *
 * Properties: a revoked device never counts; once every stolen device is
 * revoked, no attacker key counts, whatever it signed before or after; and
 * honest devices whose chain holds no revoked device keep counting.
 *
 * `certsWithoutCascade` is the rule without the cascade (an issuer only
 * needs a valid certificate, revoked or not) and the checker finds an
 * attacker device that survives its sponsor's revocation.
 * `noDeepChain` shows vouching works: a device two vouches from the root
 * comes to count.
 *
 * Run:
 *   quint run specs/certs.qnt --main=certs --invariant=safety --max-steps=10 --max-samples=20000
 */
module certsSpec {
  // Whether revoking an issuer revokes what it vouched for, as Dern does.
  const CASCADE: bool

  pure val ROOT = "root"
  pure val HONEST = Set("laptop", "phone", "tablet", "ci")
  pure val ATTACKER = Set("mallory1", "mallory2")
  pure val DEVICES = HONEST.union(ATTACKER)
  pure val MACHINES = Set("ci", "mallory2")

  type Cert = { dev: str, issuer: str }

  var certs: Set[Cert]
  var revoked: Set[str]
  var stolen: Set[str]

  pure def full(d: str): bool = not(MACHINES.contains(d))

  // One round of the verifier's fixpoint: devices whose certificate is
  // anchored in `known`.
  pure def grow(cs: Set[Cert], rv: Set[str], known: Set[str]): Set[str] =
    known.union(cs.filter(c =>
      not(rv.contains(c.dev)) and
      (c.issuer == ROOT or
        (c.issuer != c.dev and full(c.issuer) and known.contains(c.issuer)))
    ).map(c => c.dev))

  // Devices that count. Without the cascade, an issuer only needs some
  // certificate, revoked or not.
  pure def counting(cs: Set[Cert], rv: Set[str]): Set[str] =
    val issuerRevoked = if (CASCADE) rv else Set()
    val anchored = 1.to(DEVICES.size()).fold(Set(), (k, _) => grow(cs, issuerRevoked, k))
    anchored.filter(d => not(rv.contains(d)))

  val counts = counting(certs, revoked)

  action init = all {
    certs' = Set({ dev: "laptop", issuer: ROOT }),
    revoked' = Set(),
    stolen' = Set(),
  }

  // The owner enrols an honest device from a full device that counts, or
  // with the recovery kit.
  action enrol = all {
    nondet issuer = counts.filter(full).union(Set(ROOT)).oneOf()
    nondet dev = HONEST.oneOf()
    all {
      not(stolen.contains(issuer)),
      certs' = certs.union(Set({ dev: dev, issuer: issuer })),
      revoked' = revoked, stolen' = stolen,
    },
  }

  // The attacker steals a device that counts.
  action steal = all {
    nondet d = HONEST.oneOf()
    all {
      counts.contains(d),
      stolen' = stolen.union(Set(d)),
      certs' = certs, revoked' = revoked,
    },
  }

  // With a stolen device or one of its own keys, the attacker vouches for
  // its own keys (or re-vouches an honest device) at any time.
  action forge = all {
    nondet issuer = stolen.union(ATTACKER).oneOf()
    nondet dev = DEVICES.oneOf()
    all {
      certs' = certs.union(Set({ dev: dev, issuer: issuer })),
      revoked' = revoked, stolen' = stolen,
    },
  }

  // The owner revokes a device with the root key.
  action revoke = all {
    nondet d = DEVICES.oneOf()
    all {
      revoked' = revoked.union(Set(d)),
      certs' = certs, stolen' = stolen,
    },
  }

  action step = any { enrol, steal, forge, revoke }

  val revokedNeverCounts = revoked.forall(d => not(counts.contains(d)))

  val theftContained =
    stolen.subseteq(revoked) implies ATTACKER.forall(d => not(counts.contains(d)))

  // An honest device certified by the kit, or vouched for by honest devices
  // that are all unrevoked, still counts.
  val honestUnaffected =
    val clean = certs.filter(c => c.issuer == ROOT or not(stolen.union(ATTACKER).contains(c.issuer)))
    counting(clean, revoked).filter(d => HONEST.contains(d) and not(stolen.contains(d)))
      .forall(d => counts.contains(d))

  val safety = revokedNeverCounts and theftContained and honestUnaffected

  // Witness: a device two vouches from the root never counts.
  val noDeepChain = not(certs.exists(c =>
    counts.contains(c.dev) and c.issuer != ROOT and
    certs.exists(p => p.dev == c.issuer and p.issuer != ROOT and counts.contains(p.dev))))
}

module certs {
  import certsSpec(CASCADE = true).*
}

module certsWithoutCascade {
  import certsSpec(CASCADE = false).*
}
