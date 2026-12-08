# Formal models

[Quint](https://quint-lang.org) models of the parts of Dern where a design
mistake would be a security bug and where interleavings are easy to get
wrong. Each models the Rust code it names, plus an attacker.

| Spec | Models | Safety properties |
|---|---|---|
| `membership.qnt` | `membership`, `rotation`, `Engine::share`/`unshare`/`sweep`, `view` acceptance | the authority stays owner; nobody outside a vault holds its current key; every accepted write comes from a current writer; a sweep leaves no expired grant |
| `membershiplog.qnt` | `MembershipLog::verify` on a fresh device; the authority's laptop and phone, a co-owner who is later removed, revocation of the laptop, and attackers who forge entries anywhere with ground digests | `noForkAccepted`: a fresh device never follows a branch the authority did not write; `freshDeviceSeesHead`: it sees the authority's latest entry, even after the device that created the vault is revoked |
| `pairing.qnt` | `pairing` sponsor/joiner FSMs, a network attacker who may hold a leaked ticket | only approved keys are certified; the user only ever approves the joiner's keys; an enrolled joiner holds a certificate for its own keys; no account keys on the wire |
| `certs.qnt` | `VerifiedAccount::verify` with devices vouching for devices, an attacker who steals devices and signs vouches at any time, and root revocations | a revoked device never counts; once every stolen device is revoked no attacker key counts; honest devices with a clean chain keep counting |
| `rollback.qnt` | `view::build` freshness rules, a host serving any subset of records and any epoch at or above the accepted one | accepted state only moves forward; the accepted record exists |

Each spec also has a check that must fail, so a passing run is not vacuous:
`membershipWithoutDemotionRotation` drops key rotation on demotion and the
checker finds a demoted writer whose writes are still accepted;
`membershipLogAsBefore` is the log rule up to `07d154d` and violates both
log properties;
`certsWithoutCascade` drops the cascade and an attacker device outlives its
sponsor's revocation;
`pairingCompletes`, `noDeepChain` and `witnessNoProgress` show pairing
completes, vouch chains form and items advance.

```sh
npm i -g @informalsystems/quint
scripts/quint.sh            # simulation, 10k traces per property
quint verify specs/membership.qnt --main=membership --invariant=safety --max-steps=8   # bounded model checking, needs Java
```

Everything else (parsers, crypto round-trips, the item chain rules, the
CLI's input handling) is covered by property tests (`proptest`) and fuzz
targets (`fuzz/`).
