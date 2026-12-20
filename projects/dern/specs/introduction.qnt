// -*- mode: Bluespec; -*-
/**
 * Dern teammate verification with a short code (`dern_core::introduction`)
 * against a network attacker who controls the host's PDS and what each side
 * fetches.
 *
 * Models:
 *  - the host committing to its own root and nonce in `Commit`, the guest
 *    answering with its nonce, and the host revealing its nonce only after it
 *    has the guest's;
 *  - the guest checking the reveal against the commitment before it shows a
 *    code;
 *  - an attacker who serves either side a root of its choosing and injects
 *    any `Commit`, `Nonce` or `Reveal`;
 *  - the two people comparing codes and confirming on both screens, which is
 *    the only way anything is pinned.
 *
 * Codes are exact tuples, so a lucky six-digit collision is outside the
 * model. What it checks is that the host root and nonce in the guest's code
 * were fixed before the guest's nonce existed, which is what leaves an
 * attacker one guess per run.
 *
 * Run:
 *   quint run specs/introduction.qnt --main=introduction --invariant=safety --max-steps=12
 */
module introductionSpec {
  // Whether the guest requires the reveal to open the commitment, as Dern does.
  const COMMIT: bool

  pure val HOST_ROOT = "host-root"
  pure val GUEST_ROOT = "guest-root"
  pure val ATTACKER_ROOT = "mallory-root"
  pure val ROOTS = Set(HOST_ROOT, GUEST_ROOT, ATTACKER_ROOT)
  pure val NONCES = Set(1, 2)
  pure val HOST_NONCE = 1
  pure val GUEST_NONCE = 2

  // (host root, guest root, host nonce, guest nonce)
  type Code = (str, str, int, int)

  type Msg =
    | Commit({ root: str, nonce: int })
    | Nonce(int)
    | Reveal(int)

  type HostState =
    | HStart
    | HAwaitNonce
    | HShown(Code)
    | HPinned(str)
    | HDeclined

  type GuestState =
    | GAwaitCommit
    | GAwaitReveal({ root: str, nonce: int })
    | GShown({ code: Code, committed: (str, int) })
    | GPinned(str)
    | GFailed
    | GDeclined

  var host: HostState
  var guest: GuestState
  // What each side fetched for the other's root: the attacker chooses.
  var hostSeesGuestRoot: str
  var guestSeesHostRoot: str
  var toHost: Set[Msg]
  var toGuest: Set[Msg]

  action keep(h: HostState, g: GuestState, th: Set[Msg], tg: Set[Msg]): bool = all {
    host' = h,
    guest' = g,
    toHost' = th,
    toGuest' = tg,
    hostSeesGuestRoot' = hostSeesGuestRoot,
    guestSeesHostRoot' = guestSeesHostRoot,
  }

  action init = all {
    host' = HStart,
    guest' = GAwaitCommit,
    nondet hg = ROOTS.oneOf()
    hostSeesGuestRoot' = hg,
    nondet gh = ROOTS.oneOf()
    guestSeesHostRoot' = gh,
    toHost' = Set(),
    toGuest' = Set(),
  }

  action hostBegin = all {
    host == HStart,
    keep(HAwaitNonce, guest, toHost,
      toGuest.union(Set(Commit({ root: HOST_ROOT, nonce: HOST_NONCE })))),
  }

  // The host reveals only once it holds a guest nonce, and shows its code.
  action hostOnNonce = all {
    host == HAwaitNonce,
    nondet m = toHost.oneOf()
    match m {
      | Nonce(n) =>
        keep(HShown((HOST_ROOT, hostSeesGuestRoot, HOST_NONCE, n)), guest, toHost,
          toGuest.union(Set(Reveal(HOST_NONCE))))
      | _ => keep(host, guest, toHost, toGuest)
    },
  }

  action guestOnCommit = all {
    guest == GAwaitCommit,
    nondet m = toGuest.oneOf()
    match m {
      | Commit(c) =>
        keep(host, GAwaitReveal(c), toHost.union(Set(Nonce(GUEST_NONCE))), toGuest)
      | _ => keep(host, guest, toHost, toGuest)
    },
  }

  action guestOnReveal = all {
    nondet m = toGuest.oneOf()
    match guest {
      | GAwaitReveal(c) => match m {
        | Reveal(n) =>
          if (not(COMMIT) or (c.root == guestSeesHostRoot and c.nonce == n))
            keep(host,
              GShown({ code: (guestSeesHostRoot, GUEST_ROOT, n, GUEST_NONCE), committed: (c.root, c.nonce) }),
              toHost, toGuest)
          else
            keep(host, GFailed, toHost, toGuest)
        | _ => keep(host, guest, toHost, toGuest)
      }
      | _ => keep(host, guest, toHost, toGuest)
    },
  }

  // The attacker sees everything and injects any message, in either direction.
  action attackerInject = all {
    nondet r = ROOTS.oneOf()
    nondet n = NONCES.oneOf()
    nondet toWhom = Set("host", "guest").oneOf()
    nondet kind = Set("commit", "nonce", "reveal").oneOf()
    val msg = if (kind == "commit") Commit({ root: r, nonce: n })
      else if (kind == "nonce") Nonce(n)
      else Reveal(n)
    if (toWhom == "host") keep(host, guest, toHost.union(Set(msg)), toGuest)
    else keep(host, guest, toHost, toGuest.union(Set(msg)))
  }

  // The two people compare codes. They confirm only when the codes match;
  // confirming pins the root each side's code covered.
  action peopleConfirm = all {
    match host {
      | HShown(hc) => match guest {
        | GShown(g) =>
          if (hc == g.code)
            keep(HPinned(hc._2), GPinned(g.code._1), toHost, toGuest)
          else
            keep(HDeclined, GDeclined, toHost, toGuest)
        | _ => keep(host, guest, toHost, toGuest)
      }
      | _ => keep(host, guest, toHost, toGuest)
    },
  }

  action step = any {
    hostBegin,
    hostOnNonce,
    guestOnCommit,
    guestOnReveal,
    attackerInject,
    peopleConfirm,
  }

  // The host root and nonce in the guest's code are the ones committed to
  // before the guest sent its nonce.
  val revealOpensCommitment = match guest {
    | GShown(g) => g.committed == (g.code._1, g.code._3)
    | _ => true
  }

  // Anything pinned is the other side's real root.
  val pinnedGenuine = and {
    match host { | HPinned(r) => r == GUEST_ROOT | _ => true },
    match guest { | GPinned(r) => r == HOST_ROOT | _ => true },
  }

  val safety = and {
    revealOpensCommitment,
    pinnedGenuine,
  }
}

// Dern as built.
module introduction {
  import introductionSpec(COMMIT = true).*

  // Expected to FAIL: both sides can finish and pin.
  val notBothPinned = not(and {
    match host { | HPinned(_) => true | _ => false },
    match guest { | GPinned(_) => true | _ => false },
  })

  // Expected to FAIL: a substituted root ends the exchange on the guest's side.
  val guestNeverRefuses = guest != GFailed
}

// Expected to FAIL: when the guest does not check the reveal against the
// commitment, the attacker can choose the host root and nonce in the guest's
// code after it has seen the guest's nonce, which is what grinding needs.
module introductionWithoutCommitment {
  import introductionSpec(COMMIT = false).*
}
