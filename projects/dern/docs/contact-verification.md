# Confirming a teammate with a short code

Status: design, building alongside. Tracks the teammate trust step from the
2026-12-20 improvement review.

## Why

Dern never trusts another account's root key on first use. Before you share a
vault with someone, or open one they shared with you, you compare their root
key fingerprint out of band: a 64-digit hex string from `dern anchor`, a
`_dern.<handle>` DNS TXT record, or the fingerprint in a `dern://join` link.
Reading 64 hex digits to a teammate on a call is slow and people skip it.

This replaces the comparison with a six-digit code that both people read out
and compare, the way Bluetooth numeric comparison and Signal's in-person
verification work. The fingerprint route stays for people who prefer it, and
for scripts.

## Why a code needs an exchange

A six-digit code computed only from the two published root keys is not safe.
A malicious PDS (or anyone who controls what one side fetches) can generate
about a million key pairs offline until one gives the same six digits as the
real key, then serve that key instead. Long fingerprints resist this because
there are 2^256 of them; six digits do not.

So the code also covers fresh random nonces from both sides, exchanged with
commit-then-reveal, the same pattern device pairing uses. Neither side can
choose its nonce after seeing the other's, so an attacker in the middle gets
exactly one guess per ceremony: a one in a million chance, and a failed guess
shows up as two different codes.

## Who does what

Both people run the same command at roughly the same time, naming each other:

```sh
alice$ dern contacts verify bob.example.com
bob$   dern contacts verify alice.example.com
```

The account whose DID sorts first is the **host** and the other is the
**guest**. Both sides work this out on their own, so nobody has to choose.

The exchange runs in a private space on the host's PDS of type
`academy.rawkode.dern.introduction`. Its space key is
`HKDF(sorted DIDs)`, so the guest knows where to look without being told.
The host creates it and grants the guest write access; each side writes
`academy.rawkode.dern.introductionMessage` records in its own repo there.
The host deletes the space when the exchange ends, whatever the outcome.

```text
Host (first DID)                              Guest
  fetch guest root  Rg                          fetch host root  Rh'
  nH ← random 32 bytes
  Commit{ C = H(dids, fp(Rh), nH) } ─────────▶  store C
                                                nG ← random 32 bytes
  ◀──────────────────────────────── Nonce{ nG }
  Reveal{ nH } ───────────────────────────────▶  check C = H(dids, fp(Rh'), nH)
  code = SAS(dids, fp(Rh), fp(Rg), nH, nG)      code = SAS(dids, fp(Rh'), fp(Rg'), nH, nG)
  person compares codes and confirms on both screens
  pin Rg                                        pin Rh'
```

`H` and `SAS` are domain-separated transcripts (`dern/v1/intro-commit`,
`dern/v1/intro-code`). `fp` is the same SHA-256 fingerprint `dern anchor`
prints. The code is six decimal digits taken from the code transcript, shown
as `123 456`.

Each side uses the root key it fetched itself (`Rh'`, `Rg'` above), verified
the same way as any other account: a valid root record and certificate chain.
The code is what proves both sides fetched the same keys.

## Why an attacker cannot match the codes

Suppose Mallory controls the network and serves Bob a fake host root `Rx`.
For Bob to show the same code as Alice, Mallory needs
`SAS(dids, fp(Rx), fp(Rg), nX, nG)` to equal Alice's code.

- Bob only accepts `Reveal{nX}` if it opens the commitment he received before
  he picked `nG`. Mallory had to fix `(Rx, nX)` before seeing `nG`, so the code
  Bob shows is uniformly random to her.
- Towards Alice, Mallory plays the guest. Alice reveals `nH` only after she has
  Mallory's nonce, so Alice's code is fixed before Mallory learns anything
  that would help her choose.

Each run gives Mallory one chance in a million, and a miss is visible: the
codes differ, both people are told not to confirm, and the CLI says the
network may be interfering. This is the standard argument for
commit-then-reveal short authentication strings (MANA IV).

The model in `specs/introduction.qnt` checks the ordering part: whenever the
guest shows a code, the host root and nonce in it are the ones committed to
before the guest's nonce existed, and anything pinned is the other side's real
root. The host's state machine has no way to reveal before it holds a guest
nonce. The `introductionWithoutCommitment` variant drops the guest's check and
must fail.

## What confirming does

Confirming on a screen does exactly what `dern contacts confirm` with a
fingerprint does today, with the fingerprint the code covered:
`Engine::confirm_account(TrustAnchor{did, fp})`. That pins the root, remembers
its revocations and records the contact in the personal vault's encrypted
contacts item. Nothing is pinned unless the person confirms, and declining on
either side pins nothing on that side.

The exchange does not share a vault. Once both have confirmed, the owner
shares as usual and the teammate joins without a fingerprint, because the
owner's root is already pinned.

## Messages

The records are plain JSON: they carry only DIDs, a commitment and nonces,
and the PDS already knows who is in the space. They are not encrypted or
signed, because neither side trusts the other's keys yet; the code is the
authentication. A forged or out-of-order message can only make the exchange
fail.

| Record | From | Fields |
| --- | --- | --- |
| `commit` (rkey `host-0`) | host | `hostDid`, `guestDid`, `commitment` |
| `nonce` (rkey `guest-0`) | guest | `nonce` |
| `reveal` (rkey `host-1`) | host | `nonce` |
| `reject` (rkey `<role>-r`) | either | `reason` |

Either side gives up after ten minutes. A `reject` only ends the exchange; it
never pins anything.

## Costs

- The host's PDS gets one short-lived space per verification. It can see who
  is verifying whom, which it already learns when the vault is shared.
- A new space type and collection means a new OAuth scope, so existing
  installs run `dern login` once before the first verification. The CLI says
  so if the PDS refuses with a scope error.
- Both people need to be online within the same ten minutes. The fingerprint
  route remains for anyone who is not.

## Where it lives

- `dern_core::introduction`: the two sans-IO state machines and the code.
- `dern_core::ports::IntroductionMailbox`, with an in-memory adapter for
  tests and the atproto adapter in `dern-atproto`.
- `dern contacts verify <did-or-handle>` in the CLI.
- `DernClient::confirm_account_with_code` in `dern-mobile`, behind a
  confirm-account re-authentication.
- Android: "Compare a code instead" on the join screen, beside the
  fingerprint. A share screen does not exist on Android yet, so the owner
  runs `dern contacts verify` on their computer.
