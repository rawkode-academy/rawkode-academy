# Kist

Kist (Scots for a chest you keep valuables in) is a prototype password and
secrets manager. It is end-to-end encrypted with post-quantum cryptography and
uses [atproto spaces](https://atproto.com/guides/spaces) for identity, sharing
and sync.

It covers both halves of the brief:

- **Individual (1Password-style):** a personal vault on your own PDS, device
  pairing over iroh, and a recovery kit.
- **Team (Infisical-style):** shared vaults with roles, key rotation when
  someone is removed, `kist run` to inject environment variables, and sealed
  bundles for machines.

> **Status:** prototype. The cryptography has not been reviewed. Spaces itself
> entered public beta on 1 December 2026. Do not store real secrets in it yet.

## Cryptography

Kist uses no classical signatures, and only hybrid key exchange.

| Purpose | Primitive |
| --- | --- |
| Signatures (root, devices, every record) | ML-DSA-65 (FIPS 204), context `kist/v1` |
| Key encapsulation (envelopes, pairing, bundles) | X-Wing: ML-KEM-768 + X25519 (draft-06), then HKDF-SHA256 and ChaCha20-Poly1305 |
| Item and vault-name encryption | XChaCha20-Poly1305 with 256-bit keys derived by HKDF-SHA256 |
| Local keyring | Argon2id (64 MiB, t=3), then XChaCha20-Poly1305 |
| Local database | Turso native encryption, AEGIS-256 |
| Pairing authentication | HMAC-SHA256 keyed by a 256-bit secret carried in the ticket |

atproto's own authentication is classical: session JWTs, P-256 space
credentials and repo commit signatures. So are iroh's Ed25519 endpoint
identities and TLS. Kist does not rely on any of them for confidentiality or
integrity. Everything that reaches a PDS or an iroh stream is already sealed
and signed with the keys above. A quantum attacker who breaks the transport
learns metadata, not secrets.

## Architecture

The design is hexagonal. `kist-core` is sans-IO: pure domain logic, state
machines, and ports (traits). The other crates are adapters.

```text
                ┌──────────────────────────── kist (CLI) ───────────────────────────┐
                │  clap commands → Engine<AtprotoNetwork, TursoTrustStore, Clock>   │
                └──────┬──────────────────────┬───────────────────────┬─────────────┘
                       │                      │                       │
          ┌────────────▼─────────┐  ┌─────────▼──────────┐  ┌─────────▼──────────┐
          │     kist-atproto     │  │     kist-store     │  │      kist-p2p      │
          │ Directory, Publisher,│  │ TrustStore (Turso),│  │ PairingChannel     │
          │ VaultTransport (PDS, │  │ Keyring +          │  │ (iroh / memory),   │
          │ spaces, credentials) │  │ KeyProtector       │  │ pairing drivers    │
          └────────────┬─────────┘  └─────────┬──────────┘  └─────────┬──────────┘
                       └──────────────────────┼───────────────────────┘
                                   ┌──────────▼───────────┐
                                   │      kist-core       │
                                   │ ports · engine · FSMs│
                                   │ crypto · records     │
                                   └──────────────────────┘
```

### Traits (ports)

| Trait | Purpose | Implementations |
| --- | --- | --- |
| `Signer`, `Opener` | Private keys, so hardware-backed keys can be swapped in | `MlDsaKey`, `KemKey` |
| `Directory` | Fetch other accounts' public key material | `AtprotoNetwork`, `MemoryClient` |
| `Publisher` | Write to your public repo | `AtprotoNetwork`, `MemoryClient` |
| `VaultTransport` | Spaces: create, membership, records, snapshots | `AtprotoNetwork`, `MemoryClient` |
| `TrustStore` | Pinned roots, rollback high-water marks, offline cache | `TursoTrustStore`, `MemoryTrust` |
| `Clock` | Time | `SystemClock` |
| `KeyProtector` | Seals the keyring at rest | `PassphraseProtector` |
| `PairingChannel` | Moves pairing messages | `IrohChannel`, `MemoryChannel` |
| `SponsorHooks`, `JoinerHooks` | What pairing effects do (prompt, publish, persist) | CLI, tests |
| `DidResolver` | DID → PDS | `PlcResolver` |
| `StateMachine` | The shape of every protocol | below |

### State machines

Every multi-step protocol is a pure `StateMachine`. It takes an event and
returns the next state plus effects for a driver to run. None of them do IO,
so each one is unit-tested on its own.

| Machine | States |
| --- | --- |
| `pairing::Sponsor` | AwaitingHello → AwaitingApproval → AwaitingAck → Done \| Failed |
| `pairing::Joiner` | Start → AwaitingWelcome → Enrolled \| Failed |
| `rotation::Rotation` | Planned → RevokingAccess → WrappingKeys → Reencrypting → Activating → Done |
| `device::DeviceState` | Fresh → Pairing → Active → Revoked |

Rotation is ordered so readers never see a half-rotated vault. The new epoch's
envelopes and re-encrypted items are written first. Only then does one
membership entry activate the epoch.

### Trust model

Kist treats everything a PDS returns as untrusted.

- **Accounts.** The root key (ML-DSA-65) certifies devices. Root keys are pinned
  on first use, and a change is refused. A hosted PDS holds your atproto
  signing key, which is why Kist keeps its own root.
- **Membership.** Membership is a hash-chained log. Entry 0 is signed by the
  space authority. Every later entry must be signed by an owner from the entry
  before it. Removing a member forces a new epoch.
- **Envelopes.** An envelope is accepted only if a certified device of a member
  wrapped it. Wrapping a key for someone else requires an owner.
- **Items.** An item version is accepted only if all of these hold:
  - it is in its author's own repo;
  - it is signed by a certified, unrevoked device;
  - the author held a writer role in that epoch;
  - it is encrypted under the current epoch.
- **Rollback.** Each device stores the highest version and digest it has seen
  for every item, and the head of the membership log. Anything older or
  different is refused.
- **Metadata.** Item names, fields and vault names are encrypted. Plaintexts
  are padded to 256 B / 1 KiB / 4 KiB / 16 KiB / 64 KiB. Operators still see
  member DIDs, record counts and timing.

### Records

Records use the `rawkode.academy.kist.*` namespace, with schemas in
[`lexicons/`](lexicons/). atproto reads NSID authorities in reverse, so these
resolve as `kist.academy.rawkode`. Records and OAuth `repo:` scopes work, but
the schemas can't be published for DNS lexicon resolution.

| Collection | Where | Content |
| --- | --- | --- |
| `.root` | public repo | Root key, account key |
| `.device` / `.revocation` | public repo | Device certificates and revocations |
| `.meta` | space | Membership log entry, with the vault name encrypted |
| `.envelope` | space | Vault key sealed to one device or account key |
| `.item` | space | One encrypted, signed item version |
| `.recovery` | personal `recovery` space | Account keys sealed under the recovery kit |

## Using the CLI

```sh
cargo build --release
export KIST_PDS=https://bsky.social KIST_HANDLE=you.bsky.social KIST_APP_PASSWORD=...

kist init --device-name laptop            # prints your recovery kit and trust anchor
kist item set Personal github --kind login -f username=you -f password=-
kist item get Personal github --field password

kist vault create api-prod
kist item set api-prod app --kind env -f DATABASE_URL=postgres://...
kist run --vault api-prod -- ./server

kist vault share api-prod alice.example.com --role writer   # prints a ref for alice
kist vault join at:space/did:plc:.../rawkode.academy.kist.vault/...   # on alice's side
kist vault unshare api-prod alice.example.com               # rotates the key

# New device: shows a ticket. Existing device: approves after comparing codes.
kist device join --name phone
kist device add kistpair:...
kist device list
kist device revoke <id>

# Machines: no atproto account, just a key pair and a trust anchor.
kist machine keygen --out machine.key                                  # on the machine
kist machine bundle api-prod --to kist-machine:... --out bundle.json   # on your laptop
kist machine run --key machine.key --bundle bundle.json --trust "$(kist anchor)" -- ./server
```

`KIST_PASSPHRASE` unlocks the keyring non-interactively. `KIST_HOME` moves the
state directory, which defaults to `~/.kist`.

## Testing

```sh
cargo test --workspace     # unit and scenario tests on in-memory ports and iroh loopback
```

There is also a local atproto network: a PLC directory plus two PDSes with
spaces, from `@atproto/dev-env`. Node 24 or later is required.

```sh
(cd devnet && npm install && npm start) &   # writes devnet/devnet.json
KIST_DEVNET=$PWD/devnet/devnet.json cargo test -p kist-atproto --test devnet -- --nocapture
cargo build -p kist && scripts/e2e.sh devnet/devnet.json
```

`scripts/e2e.sh` drives the CLI through the full story on those two PDSes:

1. Init and a personal secret.
2. A team vault with env items, and `kist run`.
3. Sharing with an account on the other PDS, which reads and writes.
4. Pairing a second device over iroh.
5. A machine bundle.
6. Removing the other account, which rotates the key and locks them out.
7. Recovery on a fresh device from the kit.

## Style

Formatting is rustfmt's defaults, with a maximum line width of 100. Linting is
`clippy::pedantic` plus `missing_docs` and `unsafe_code = "forbid"`. The public
API follows the Rust API Guidelines.

Google doesn't publish a standalone Rust style guide. Its public Rust guidance
(Comprehensive Rust, the Android and Chromium Rust docs) defers to rustfmt,
clippy and those API guidelines, so this setup follows that.

## Known gaps

- **Login.** It uses app-password sessions. A real client should use atproto
  OAuth with a `rawkode.academy.kist.vault` space scope.
- **Joining shared vaults.** Readers find a shared vault with `kist vault join
  <ref>`. A space only appears in `listSpaces` once you have written to it.
- **Resuming rotation.** If the process dies mid-rotation, the state machine
  can't resume. Persisting its state in the trust store is the next step.
- **Revocation scope.** Revoking a device rotates only the vaults you own.
  Owners of vaults shared with you must rotate those themselves.
- **Clients.** There are no browser, mobile or autofill clients. The core is
  sans-IO so it can be bound with uniffi or compiled to WASM.
- **Review.** There has been no external cryptographic review, and no
  key-transparency log for root keys beyond trust-on-first-use pinning.

## Licence

Kist is licensed under the GNU Affero General Public License v3.0 or later.
See [LICENSE](LICENSE).
