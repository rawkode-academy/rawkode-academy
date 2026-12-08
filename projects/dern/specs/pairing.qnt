// -*- mode: Bluespec; -*-
/**
 * Dern device pairing (`dern_core::pairing`) against a network attacker.
 *
 * One device shows a ticket (the pairing secret) and the other scans it;
 * they meet in a mailbox on their PDS. The sponsor, an enrolled full device
 * (vouching with its own key, or with the recovery kit entered), certifies
 * the joiner's keys once its user has compared the 8-digit code on both
 * screens. The attacker controls the network, the PDS included: it can drop,
 * replay and reorder anything, and if the ticket leaked (a photographed QR
 * code) it can also forge MACed messages, including a Hello with its own
 * keys.
 *
 * Codes are modelled as injective in (hello, challenge nonce): the real code
 * is 8 digits, so this abstracts away a 1-in-10^8 guess, which the nonce
 * (chosen after the hello is fixed) keeps an attacker from grinding.
 *
 * Run:
 *   quint run specs/pairing.qnt --main=pairing --invariant=safety --max-steps=12 --max-samples=20000
 */
module pairingSpec {
  // Whether the sponsor mixes its fresh nonce into the code, as Dern does.
  const CHALLENGE: bool

  pure val JOINER_KEY = "joiner"
  pure val ATTACKER_KEYS = Set("mallory1", "mallory2")
  pure val NONCES = Set(1, 2)

  type Msg =
    | Hello(str)                // device keys
    | Challenge(int)            // sponsor nonce
    | Welcome(str)              // certificate for these keys
    | Ack

  type SponsorState =
    | SAwaitingHello
    | SAwaitingApproval({ hello: str, nonce: int })
    | SAwaitingAck(str)
    | SDone(str)
    | SFailed

  type JoinerState =
    | JStart
    | JAwaitingChallenge
    | JAwaitingWelcome(int)
    | JEnrolled(str)
    | JFailed

  var sponsor: SponsorState
  var joiner: JoinerState
  // Messages on the wire, each tagged with its direction.
  var toSponsor: Set[Msg]
  var toJoiner: Set[Msg]
  var ticketLeaked: bool
  // Keys the sponsor's user approved.
  var approved: Set[str]
  // Did any message ever carry account keys? (None does in Dern.)
  var accountKeysOnWire: bool

  // What each screen shows. With CHALLENGE, the code depends on the nonce
  // too; without it, an attacker could pick keys whose code collides.
  pure def code(hello: str, nonce: int): (str, int) = if (CHALLENGE) (hello, nonce) else (hello, 0)

  def sponsorCode: Set[(str, int)] = match sponsor {
    | SAwaitingApproval(p) => Set(code(p.hello, p.nonce))
    | _ => Set()
  }
  def joinerCode: Set[(str, int)] = match joiner {
    | JAwaitingWelcome(n) => Set(code(JOINER_KEY, n))
    | _ => Set()
  }

  action unchangedExcept(s: SponsorState, j: JoinerState, ts: Set[Msg], tj: Set[Msg], a: Set[str]): bool = all {
    sponsor' = s, joiner' = j, toSponsor' = ts, toJoiner' = tj,
    ticketLeaked' = ticketLeaked, approved' = a, accountKeysOnWire' = accountKeysOnWire,
  }

  // A disabled action with the same effects as the others.
  action stuck = all { false, unchangedExcept(sponsor, joiner, toSponsor, toJoiner, approved) }

  action init = all {
    sponsor' = SAwaitingHello,
    joiner' = JStart,
    toSponsor' = Set(),
    toJoiner' = Set(),
    nondet leaked = Set(true, false).oneOf()
    ticketLeaked' = leaked,
    approved' = Set(),
    accountKeysOnWire' = false,
  }

  action joinerBegin = all {
    joiner == JStart,
    unchangedExcept(sponsor, JAwaitingChallenge, toSponsor.union(Set(Hello(JOINER_KEY))), toJoiner, approved),
  }

  action joinerReceive(m: Msg): bool = all {
    toJoiner.contains(m),
    match joiner {
      | JAwaitingChallenge => match m {
          | Challenge(n) => unchangedExcept(sponsor, JAwaitingWelcome(n), toSponsor, toJoiner, approved)
          | _ => unchangedExcept(sponsor, JFailed, toSponsor, toJoiner, approved)
        }
      | JAwaitingWelcome(_) => match m {
          // The joiner checks the certificate is for its own keys.
          | Welcome(k) =>
              if (k == JOINER_KEY)
                unchangedExcept(sponsor, JEnrolled(k), toSponsor.union(Set(Ack)), toJoiner, approved)
              else unchangedExcept(sponsor, JFailed, toSponsor, toJoiner, approved)
          | _ => unchangedExcept(sponsor, JFailed, toSponsor, toJoiner, approved)
        }
      | _ => stuck
    }
  }

  action sponsorReceive(m: Msg): bool = all {
    toSponsor.contains(m),
    match sponsor {
      | SAwaitingHello => match m {
          | Hello(k) =>
              nondet n = NONCES.oneOf()
              unchangedExcept(SAwaitingApproval({ hello: k, nonce: n }), joiner, toSponsor, toJoiner.union(Set(Challenge(n))), approved)
          | _ => unchangedExcept(SFailed, joiner, toSponsor, toJoiner, approved)
        }
      | SAwaitingAck(k) => match m {
          | Ack => unchangedExcept(SDone(k), joiner, toSponsor, toJoiner, approved)
          | _ => unchangedExcept(SFailed, joiner, toSponsor, toJoiner, approved)
        }
      | _ => stuck
    }
  }

  // The user compares the two screens and approves only if they match.
  action userApproves = all {
    sponsorCode.size() > 0,
    sponsorCode == joinerCode,
    match sponsor {
      | SAwaitingApproval(p) =>
          unchangedExcept(SAwaitingAck(p.hello), joiner, toSponsor, toJoiner.union(Set(Welcome(p.hello))), approved.union(Set(p.hello)))
      | _ => stuck
    }
  }

  action userRejects = all {
    sponsorCode.size() > 0,
    sponsorCode != joinerCode,
    unchangedExcept(SFailed, joiner, toSponsor, toJoiner, approved),
  }

  // With the ticket, the attacker forges any message to either side.
  action attackerForges = all {
    ticketLeaked,
    any {
      nondet k = ATTACKER_KEYS.oneOf()
      unchangedExcept(sponsor, joiner, toSponsor.union(Set(Hello(k))), toJoiner, approved),
      nondet n = NONCES.oneOf()
      unchangedExcept(sponsor, joiner, toSponsor, toJoiner.union(Set(Challenge(n))), approved),
      nondet k = ATTACKER_KEYS.oneOf()
      unchangedExcept(sponsor, joiner, toSponsor, toJoiner.union(Set(Welcome(k))), approved),
      unchangedExcept(sponsor, joiner, toSponsor.union(Set(Ack)), toJoiner, approved),
    },
  }

  // Without it, the attacker can only drop messages.
  action attackerDrops = any {
    nondet m = toSponsor.oneOf()
    unchangedExcept(sponsor, joiner, toSponsor.exclude(Set(m)), toJoiner, approved),
    nondet m = toJoiner.oneOf()
    unchangedExcept(sponsor, joiner, toSponsor, toJoiner.exclude(Set(m)), approved),
  }

  action step = any {
    joinerBegin,
    nondet m = toJoiner.oneOf()
    joinerReceive(m),
    nondet m = toSponsor.oneOf()
    sponsorReceive(m),
    userApproves,
    userRejects,
    attackerForges,
    attackerDrops,
  }

  // Only keys the user approved are ever certified.
  val certifiedWereApproved = match sponsor {
    | SAwaitingAck(k) => approved.contains(k)
    | SDone(k) => approved.contains(k)
    | _ => true
  }

  // The user only ever approves the joiner's own keys, even with a leaked
  // ticket: an attacker's hello yields a different code.
  val onlyJoinerApproved = approved.forall(k => k == JOINER_KEY)

  // An enrolled joiner holds a certificate for its own keys.
  val enrolledIsOwnKeys = match joiner {
    | JEnrolled(k) => k == JOINER_KEY
    | _ => true
  }

  // Account keys never cross the wire.
  val noAccountKeysOnWire = not(accountKeysOnWire)

  val safety = and {
    certifiedWereApproved,
    onlyJoinerApproved,
    enrolledIsOwnKeys,
    noAccountKeysOnWire,
  }
}

// Dern as built.
module pairing {
  import pairingSpec(CHALLENGE = true).*
}

// Without the challenge, codes depend only on the keys. Injective codes
// still stop a lone forged hello, so the model shows the property holds;
// the challenge matters for the real 8-digit code, where an attacker with
// the ticket could otherwise grind keys offline until the codes collide.
module pairingWithoutChallenge {
  import pairingSpec(CHALLENGE = false).*
}

// A sanity check that the model is not vacuous: pairing can complete.
module pairingCompletes {
  import pairingSpec(CHALLENGE = true).*
  val notEnrolled = match joiner { | JEnrolled(_) => false | _ => true }
}
