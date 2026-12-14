// -*- mode: Bluespec; -*-
/**
 * Dern device pairing (`dern_core::pairing`) against a network attacker.
 *
 * Models:
 *  - `Certifier::Root` and `Certifier::Device` (vouched device chains);
 *  - XChaCha20-Poly1305 authenticated messages under `PairingSecret`
 *    (including authenticated `Reject` — unauthenticated `Reject` is ignored);
 *  - dual-side 8-digit SAS confirmation (`Joiner::AwaitingApproval` and
 *    `Sponsor::AwaitingApproval`), in either approval order;
 *  - `expected_did` enforcement on `Joiner::on_welcome`;
 *  - the code covering the sponsor's root, which the joiner then requires
 *    of the welcome before it pins that root;
 *  - the joiner's nonce, committed to in `Hello` and revealed in `Reveal`
 *    after the sponsor's challenge, which the sponsor checks against the
 *    commitment before it shows a code. Codes are modelled as exact tuples,
 *    so grinding an 8-digit code is outside this model; what it checks is
 *    that a revealed nonce is always the one committed to before the
 *    sponsor's nonce was known, which is what makes grinding hopeless;
 *  - non-vacuous `noAccountKeysOnWire` checked directly over wire messages.
 *
 * Run:
 *   quint run specs/pairing.qnt --main=pairing --invariant=safety --max-steps=16 --max-samples=20000
 *   quint verify specs/pairing.qnt --main=pairing --invariant=safety --max-steps=10
 */
module pairingSpec {
  // Whether the sponsor mixes its fresh nonce into the code, as Dern does.
  const CHALLENGE: bool
  // Whether Welcome ever leaks secret account keys (false in Dern).
  const LEAK_ACCOUNT_KEYS: bool
  // Whether the code covers the sponsor's root and the joiner requires the
  // welcome to carry that root, as Dern does.
  const BIND_ROOT: bool
  // Whether the sponsor requires the revealed joiner nonce to open the
  // commitment in the hello, as Dern does.
  const COMMIT: bool

  pure val EXPECTED_DID = "did:alice"
  pure val OTHER_DID = "did:mallory"
  pure val DIDS = Set(EXPECTED_DID, OTHER_DID)
  pure val JOINER_KEY = "joiner"
  pure val SPONSOR_DEV = "laptop"
  pure val ATTACKER_KEYS = Set("mallory1", "mallory2")
  pure val NONCES = Set(1, 2)
  // The nonce the honest joiner commits to.
  pure val JOINER_NONCE = 1
  pure val ROOT_KEY = "root"
  pure val ATTACKER_ROOT = "mallory-root"
  pure val ROOTS = Set(ROOT_KEY, ATTACKER_ROOT)

  type DeviceKind = Full | Machine

  type Cert = {
    dev: str,
    issuer: str,
    kind: DeviceKind,
  }

  type WirePayload =
    | Hello({ key: str, commit: int })
    | Reveal({ nonce: int, challengeNonce: int })
    | Challenge({ nonce: int, helloKey: str, root: str })
    | Welcome({
        did: str,
        root: str,
        cert: Cert,
        chain: List[Cert],
        challengeNonce: int,
        carriesAccountSecret: bool,
      })
    | Ack(int)
    | Reject({ from: str, reason: str })

  // `authValid` models XChaCha20-Poly1305 AEAD verification with AAD
  // `(session, from, seq)` under `PairingSecret`.
  type WireMsg = {
    payload: WirePayload,
    from: str,
    seq: int,
    authValid: bool,
  }

  type SponsorState =
    | SAwaitingHello
    | SAwaitingReveal({ hello: str, commit: int, nonce: int })
    | SAwaitingApproval({ hello: str, nonce: int, commit: int, joinerNonce: int })
    | SAwaitingAck({ dev: str, nonce: int })
    | SDone(str)
    | SFailed(str)

  type JoinerState =
    | JStart
    | JAwaitingChallenge
    | JAwaitingApproval({ nonce: int, root: str })
    | JAwaitingWelcome({ nonce: int, root: str })
    | JEnrolled({ did: str, dev: str, root: str, viaDeviceChain: bool })
    | JFailed(str)

  var sponsor: SponsorState
  var joiner: JoinerState
  var sponsorViaDevice: bool
  var toSponsor: Set[WireMsg]
  var toJoiner: Set[WireMsg]
  var ticketLeaked: bool
  var sponsorScreen: Set[(str, int, int, str)]
  var joinerScreen: Set[(str, int, int, str)]
  var approvedBySponsor: Set[str]
  var joinerApproved: bool
  var sponsorRejected: bool
  var joinerRejected: bool

  pure def code(hello: str, nonce: int, joinerNonce: int, root: str): (str, int, int, str) =
    (hello, if (CHALLENGE) nonce else 0, joinerNonce, if (BIND_ROOT) root else "")

  // Models `cert::verify_chain` on the Welcome's `(root, chain, cert)`.
  pure def validWelcomeChain(root: str, chain: List[Cert], leaf: Cert): bool = {
    val allCerts = chain.append(leaf)
    val anchored = 1.to(3).fold(Set(), (known, _) =>
      known.union(allCerts.foldl(Set(), (acc, c) =>
        if (c.issuer == root) acc.union(Set(c.dev))
        else if (c.issuer != c.dev and known.contains(c.issuer) and
          allCerts.foldl(false, (ok, p) => ok or (p.dev == c.issuer and p.kind == Full)))
          acc.union(Set(c.dev))
        else acc
      ))
    )
    anchored.contains(leaf.dev)
  }

  pure def carriesSecret(w: WireMsg): bool = match w.payload {
    | Welcome(p) => p.carriesAccountSecret
    | _ => false
  }

  action unchangedAll(
    s: SponsorState,
    j: JoinerState,
    ts: Set[WireMsg],
    tj: Set[WireMsg],
    sc: Set[(str, int, int, str)],
    jc: Set[(str, int, int, str)],
    appS: Set[str],
    appJ: bool,
    rejS: bool,
    rejJ: bool
  ): bool = all {
    sponsor' = s,
    joiner' = j,
    toSponsor' = ts,
    toJoiner' = tj,
    sponsorScreen' = sc,
    joinerScreen' = jc,
    approvedBySponsor' = appS,
    joinerApproved' = appJ,
    sponsorRejected' = rejS,
    joinerRejected' = rejJ,
    sponsorViaDevice' = sponsorViaDevice,
    ticketLeaked' = ticketLeaked,
  }

  action stuck = all {
    false,
    unchangedAll(
      sponsor, joiner, toSponsor, toJoiner, sponsorScreen, joinerScreen,
      approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected
    ),
  }

  action init = all {
    sponsor' = SAwaitingHello,
    joiner' = JStart,
    nondet viaDev = Set(true, false).oneOf()
    sponsorViaDevice' = viaDev,
    toSponsor' = Set(),
    toJoiner' = Set(),
    nondet leaked = Set(true, false).oneOf()
    ticketLeaked' = leaked,
    sponsorScreen' = Set(),
    joinerScreen' = Set(),
    approvedBySponsor' = Set(),
    joinerApproved' = false,
    sponsorRejected' = false,
    joinerRejected' = false,
  }

  action joinerBegin = all {
    joiner == JStart,
    unchangedAll(
      sponsor,
      JAwaitingChallenge,
      toSponsor.union(Set({ payload: Hello({ key: JOINER_KEY, commit: JOINER_NONCE }), from: "joiner", seq: 0, authValid: true })),
      toJoiner,
      sponsorScreen,
      joinerScreen,
      approvedBySponsor,
      joinerApproved,
      sponsorRejected,
      joinerRejected
    ),
  }

  action joinerReceive(w: WireMsg): bool = all {
    toJoiner.contains(w),
    // Unauthenticated AEAD packets (including forged Rejects) are dropped.
    w.authValid,
    match joiner {
      | JAwaitingChallenge =>
          if (w.from == "sponsor" and w.seq == 0) match w.payload {
            | Challenge(c) =>
                if (c.helloKey == JOINER_KEY)
                  unchangedAll(
                    sponsor,
                    JAwaitingApproval({ nonce: c.nonce, root: c.root }),
                    // The sponsor's nonce is fixed, so the joiner reveals its own.
                    toSponsor.union(Set({ payload: Reveal({ nonce: JOINER_NONCE, challengeNonce: c.nonce }), from: "joiner", seq: 1, authValid: true })),
                    toJoiner,
                    sponsorScreen,
                    Set(code(JOINER_KEY, c.nonce, JOINER_NONCE, c.root)),
                    approvedBySponsor,
                    joinerApproved,
                    sponsorRejected,
                    joinerRejected
                  )
                else
                  unchangedAll(sponsor, JFailed("bad challenge digest"), toSponsor, toJoiner, sponsorScreen, Set(), approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected)
            | Reject(r) =>
                unchangedAll(sponsor, JFailed(r.reason), toSponsor, toJoiner, sponsorScreen, Set(), approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected)
            | _ => stuck
          } else stuck
      | JAwaitingApproval(_) =>
          if (w.from == "sponsor" and w.seq == 1) match w.payload {
            | Reject(r) =>
                unchangedAll(sponsor, JFailed(r.reason), toSponsor, toJoiner, sponsorScreen, Set(), approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected)
            | _ => stuck
          } else stuck
      | JAwaitingWelcome(a) =>
          if (w.from == "sponsor" and w.seq == 1) match w.payload {
            | Welcome(p) =>
                if (
                  p.challengeNonce == a.nonce
                  and (not(BIND_ROOT) or p.root == a.root)
                  and p.did == EXPECTED_DID
                  and p.cert.dev == JOINER_KEY
                  and validWelcomeChain(p.root, p.chain, p.cert)
                )
                  unchangedAll(
                    sponsor,
                    JEnrolled({
                      did: p.did,
                      dev: p.cert.dev,
                      root: p.root,
                      viaDeviceChain: p.cert.issuer != p.root,
                    }),
                    toSponsor.union(Set({ payload: Ack(a.nonce), from: "joiner", seq: 2, authValid: true })),
                    toJoiner,
                    sponsorScreen,
                    joinerScreen,
                    approvedBySponsor,
                    joinerApproved,
                    sponsorRejected,
                    joinerRejected
                  )
                else
                  unchangedAll(sponsor, JFailed("welcome rejected"), toSponsor, toJoiner, sponsorScreen, Set(), approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected)
            | Reject(r) =>
                unchangedAll(sponsor, JFailed(r.reason), toSponsor, toJoiner, sponsorScreen, Set(), approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected)
            | _ => stuck
          } else stuck
      | _ => stuck
    }
  }

  action sponsorReceive(w: WireMsg): bool = all {
    toSponsor.contains(w),
    w.authValid,
    match sponsor {
      | SAwaitingHello =>
          if (w.from == "joiner" and w.seq == 0) match w.payload {
            | Hello(h) =>
                nondet n = NONCES.oneOf()
                unchangedAll(
                  SAwaitingReveal({ hello: h.key, commit: h.commit, nonce: n }),
                  joiner,
                  toSponsor,
                  toJoiner.union(Set({ payload: Challenge({ nonce: n, helloKey: h.key, root: ROOT_KEY }), from: "sponsor", seq: 0, authValid: true })),
                  sponsorScreen,
                  joinerScreen,
                  approvedBySponsor,
                  joinerApproved,
                  sponsorRejected,
                  joinerRejected
                )
            | Reject(r) =>
                unchangedAll(SFailed(r.reason), joiner, toSponsor, toJoiner, Set(), joinerScreen, approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected)
            | _ => stuck
          } else stuck
      | SAwaitingReveal(a) =>
          if (w.from == "joiner" and w.seq == 1) match w.payload {
            | Reveal(r) =>
                if (r.challengeNonce == a.nonce and (not(COMMIT) or r.nonce == a.commit))
                  unchangedAll(
                    SAwaitingApproval({ hello: a.hello, nonce: a.nonce, commit: a.commit, joinerNonce: r.nonce }),
                    joiner,
                    toSponsor,
                    toJoiner,
                    Set(code(a.hello, a.nonce, r.nonce, ROOT_KEY)),
                    joinerScreen,
                    approvedBySponsor,
                    joinerApproved,
                    sponsorRejected,
                    joinerRejected
                  )
                else
                  unchangedAll(SFailed("bad reveal"), joiner, toSponsor, toJoiner, Set(), joinerScreen, approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected)
            | Reject(r) =>
                unchangedAll(SFailed(r.reason), joiner, toSponsor, toJoiner, Set(), joinerScreen, approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected)
            | _ => stuck
          } else stuck
      | SAwaitingApproval(_) =>
          if (w.from == "joiner" and w.seq == 2) match w.payload {
            | Reject(r) =>
                unchangedAll(SFailed(r.reason), joiner, toSponsor, toJoiner, Set(), joinerScreen, approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected)
            | _ => stuck
          } else stuck
      | SAwaitingAck(a) =>
          if (w.from == "joiner" and w.seq == 2) match w.payload {
            | Ack(n) =>
                if (n == a.nonce)
                  unchangedAll(SDone(a.dev), joiner, toSponsor, toJoiner, sponsorScreen, joinerScreen, approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected)
                else stuck
            | Reject(r) =>
                unchangedAll(SFailed(r.reason), joiner, toSponsor, toJoiner, Set(), joinerScreen, approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected)
            | _ => stuck
          } else stuck
      | _ => stuck
    }
  }

  // Sponsor's user compares the two screens and approves only if they match.
  action userApprovesSponsor = all {
    sponsorScreen.size() > 0,
    joinerScreen.size() > 0,
    sponsorScreen == joinerScreen,
    match sponsor {
      | SAwaitingApproval(p) => {
          val cert =
            if (sponsorViaDevice) { dev: p.hello, issuer: SPONSOR_DEV, kind: Full }
            else { dev: p.hello, issuer: ROOT_KEY, kind: Full }
          val chain =
            if (sponsorViaDevice) List({ dev: SPONSOR_DEV, issuer: ROOT_KEY, kind: Full })
            else List()
          unchangedAll(
            SAwaitingAck({ dev: p.hello, nonce: p.nonce }),
            joiner,
            toSponsor,
            toJoiner.union(Set({
              payload: Welcome({
                did: EXPECTED_DID,
                root: ROOT_KEY,
                cert: cert,
                chain: chain,
                challengeNonce: p.nonce,
                carriesAccountSecret: LEAK_ACCOUNT_KEYS,
              }),
              from: "sponsor",
              seq: 1,
              authValid: true,
            })),
            sponsorScreen,
            joinerScreen,
            approvedBySponsor.union(Set(p.hello)),
            joinerApproved,
            sponsorRejected,
            joinerRejected
          )
        }
      | _ => stuck
    }
  }

  // Joiner's user independently compares SAS in `JAwaitingApproval` before
  // allowing `Welcome` to be accepted or `StoreIdentity` to run.
  action userApprovesJoiner = all {
    sponsorScreen.size() > 0,
    joinerScreen.size() > 0,
    sponsorScreen == joinerScreen,
    match joiner {
      | JAwaitingApproval(n) =>
          unchangedAll(sponsor, JAwaitingWelcome(n), toSponsor, toJoiner, sponsorScreen, joinerScreen, approvedBySponsor, true, sponsorRejected, joinerRejected)
      | _ => stuck
    }
  }

  action userRejectsSponsor = all {
    match sponsor { | SAwaitingApproval(_) => true | _ => false },
    joinerScreen.size() > 0,
    sponsorScreen != joinerScreen,
    unchangedAll(
      SFailed("user-rejected"),
      joiner,
      toSponsor,
      toJoiner.union(Set({ payload: Reject({ from: "sponsor", reason: "user-rejected" }), from: "sponsor", seq: 1, authValid: true })),
      Set(),
      joinerScreen,
      approvedBySponsor,
      joinerApproved,
      true,
      joinerRejected
    ),
  }

  action userRejectsJoiner = all {
    match joiner { | JAwaitingApproval(_) => true | _ => false },
    sponsorScreen.size() > 0,
    sponsorScreen != joinerScreen,
    unchangedAll(
      sponsor,
      JFailed("user-rejected"),
      toSponsor.union(Set({ payload: Reject({ from: "joiner", reason: "user-rejected" }), from: "joiner", seq: 2, authValid: true })),
      toJoiner,
      sponsorScreen,
      Set(),
      approvedBySponsor,
      joinerApproved,
      sponsorRejected,
      true
    ),
  }

  // Attacker with leaked ticket forges valid AEAD messages (including wrong DID
  // in Welcome or authenticated Reject). Without ticket, attacker can only send
  // unauthenticated Rejects (`authValid = false`), which AEAD rejects.
  action attackerSends = any {
    all {
      ticketLeaked,
      any {
        nondet k = ATTACKER_KEYS.oneOf()
        nondet c = NONCES.oneOf()
        unchangedAll(sponsor, joiner, toSponsor.union(Set({ payload: Hello({ key: k, commit: c }), from: "joiner", seq: 0, authValid: true })), toJoiner, sponsorScreen, joinerScreen, approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected),
        // A reveal chosen after seeing the sponsor's nonce.
        nondet rn = NONCES.oneOf()
        nondet cn = NONCES.oneOf()
        unchangedAll(sponsor, joiner, toSponsor.union(Set({ payload: Reveal({ nonce: rn, challengeNonce: cn }), from: "joiner", seq: 1, authValid: true })), toJoiner, sponsorScreen, joinerScreen, approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected),
        nondet n = NONCES.oneOf()
        nondet r = ROOTS.oneOf()
        unchangedAll(sponsor, joiner, toSponsor, toJoiner.union(Set({ payload: Challenge({ nonce: n, helloKey: JOINER_KEY, root: r }), from: "sponsor", seq: 0, authValid: true })), sponsorScreen, joinerScreen, approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected),
        // A forged welcome may carry the attacker's own root, which certifies
        // whatever it likes; it cannot sign with the account's root.
        nondet k = ATTACKER_KEYS.union(Set(JOINER_KEY)).oneOf()
        nondet d = DIDS.oneOf()
        nondet n = NONCES.oneOf()
        nondet r = ROOTS.oneOf()
        unchangedAll(sponsor, joiner, toSponsor, toJoiner.union(Set({
          payload: Welcome({
            did: d,
            root: r,
            cert: { dev: k, issuer: r, kind: Full },
            chain: List(),
            challengeNonce: n,
            carriesAccountSecret: false,
          }),
          from: "sponsor",
          seq: 1,
          authValid: true,
        })), sponsorScreen, joinerScreen, approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected),
        unchangedAll(sponsor, joiner, toSponsor.union(Set({ payload: Reject({ from: "joiner", reason: "forged-reject" }), from: "joiner", seq: 2, authValid: true })), toJoiner, sponsorScreen, joinerScreen, approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected),
        unchangedAll(sponsor, joiner, toSponsor, toJoiner.union(Set({ payload: Reject({ from: "sponsor", reason: "forged-reject" }), from: "sponsor", seq: 1, authValid: true })), sponsorScreen, joinerScreen, approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected),
      },
    },
    all {
      not(ticketLeaked),
      any {
        unchangedAll(sponsor, joiner, toSponsor.union(Set({ payload: Reject({ from: "joiner", reason: "spoofed-reject" }), from: "joiner", seq: 2, authValid: false })), toJoiner, sponsorScreen, joinerScreen, approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected),
        unchangedAll(sponsor, joiner, toSponsor, toJoiner.union(Set({ payload: Reject({ from: "sponsor", reason: "spoofed-reject" }), from: "sponsor", seq: 1, authValid: false })), sponsorScreen, joinerScreen, approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected),
      },
    },
  }

  action attackerDrops = any {
    nondet w = toSponsor.oneOf()
    unchangedAll(sponsor, joiner, toSponsor.exclude(Set(w)), toJoiner, sponsorScreen, joinerScreen, approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected),
    nondet w = toJoiner.oneOf()
    unchangedAll(sponsor, joiner, toSponsor, toJoiner.exclude(Set(w)), sponsorScreen, joinerScreen, approvedBySponsor, joinerApproved, sponsorRejected, joinerRejected),
  }

  action step = any {
    joinerBegin,
    nondet w = toJoiner.oneOf()
    joinerReceive(w),
    nondet w = toSponsor.oneOf()
    sponsorReceive(w),
    userApprovesSponsor,
    userApprovesJoiner,
    userRejectsSponsor,
    userRejectsJoiner,
    attackerSends,
    attackerDrops,
  }

  // ── Safety Properties ──────────────────────────────────────────────────

  // The sponsor shows a code only for the joiner nonce the hello committed
  // to, which was fixed before the sponsor's nonce was known.
  val revealOpensCommitment = match sponsor {
    | SAwaitingApproval(p) => p.joinerNonce == p.commit
    | _ => true
  }

  // Sponsor only certifies keys the user approved.
  val certifiedWereApproved = match sponsor {
    | SAwaitingAck(a) => approvedBySponsor.contains(a.dev)
    | SDone(k) => approvedBySponsor.contains(k)
    | _ => true
  }

  // Sponsor's user only ever approves the joiner's own keys.
  val onlyJoinerApproved = approvedBySponsor.forall(k => k == JOINER_KEY)

  // Joiner enrolls only after explicit Joiner-side SAS approval, only for
  // `expected_did`, only for its own keys, and pins only the account's root.
  val enrolledIsOwnKeysAndDid = match joiner {
    | JEnrolled(e) =>
        joinerApproved and e.did == EXPECTED_DID and e.dev == JOINER_KEY and e.root == ROOT_KEY
    | _ => true
  }

  // No message ever placed on the wire carries secret account keys.
  val noAccountKeysOnWire =
    toSponsor.union(toJoiner).forall(w => not(carriesSecret(w)))

  // Without the pairing secret, an attacker cannot inject an unauthenticated Reject.
  val unauthenticatedRejectIgnored =
    (not(ticketLeaked) and not(sponsorRejected) and not(joinerRejected)) implies
      (match sponsor { | SFailed(_) => false | _ => true }
       and match joiner { | JFailed(_) => false | _ => true })

  val safety = and {
    revealOpensCommitment,
    certifiedWereApproved,
    onlyJoinerApproved,
    enrolledIsOwnKeysAndDid,
    noAccountKeysOnWire,
    unauthenticatedRejectIgnored,
  }
}

// Dern as built.
module pairing {
  import pairingSpec(CHALLENGE = true, LEAK_ACCOUNT_KEYS = false, BIND_ROOT = true, COMMIT = true).*
}

// Without challenge nonce, codes depend only on keys.
module pairingWithoutChallenge {
  import pairingSpec(CHALLENGE = false, LEAK_ACCOUNT_KEYS = false, BIND_ROOT = true, COMMIT = true).*
}

// Sanity check (expected to FAIL): pairing completes (both Root and Device chain).
module pairingCompletes {
  import pairingSpec(CHALLENGE = true, LEAK_ACCOUNT_KEYS = false, BIND_ROOT = true, COMMIT = true).*
  val notEnrolled = match joiner { | JEnrolled(_) => false | _ => true }
  val notEnrolledViaDeviceChain = match joiner {
    | JEnrolled(e) => not(e.viaDeviceChain)
    | _ => true
  }
}

// Sanity check (expected to FAIL): verifies `noAccountKeysOnWire` is non-vacuous.
module pairingLeakyWire {
  import pairingSpec(CHALLENGE = true, LEAK_ACCOUNT_KEYS = true, BIND_ROOT = true, COMMIT = true).*
}

// Expected to FAIL: when the code does not cover the root, a ticket holder
// relays the real hello and challenge, then swaps in a welcome with its own
// root and the joiner pins it.
module pairingWithoutRootBinding {
  import pairingSpec(CHALLENGE = true, LEAK_ACCOUNT_KEYS = false, BIND_ROOT = false, COMMIT = true).*
}

// Expected to FAIL: when the sponsor does not check the reveal against the
// hello's commitment, the joiner side can pick its nonce after seeing the
// sponsor's.
module pairingWithoutCommitment {
  import pairingSpec(CHALLENGE = true, LEAK_ACCOUNT_KEYS = false, BIND_ROOT = true, COMMIT = false).*
}
