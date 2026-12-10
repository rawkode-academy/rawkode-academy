# Dern

Dern (Scots for secret or hidden) is a prototype password and
secrets manager. It is end-to-end encrypted with post-quantum cryptography and
uses [atproto spaces](https://atproto.com/guides/spaces) for identity, sharing
and sync.

It covers both halves of the brief:

- **Individual (1Password-style):** a personal vault on your own PDS, typed
  items (logins, cards, passports, your own types), device pairing by QR code through your PDS,
  and a recovery kit.
- **Team (Infisical-style):** shared vaults with roles and time-limited
  grants, sharing a single item, key rotation when someone is removed or
  demoted, `dern run` to inject environment variables, and sealed bundles for
  machines.

Item types and environments are defined in [CUE](https://cuelang.org),
evaluated in-process by [cuengine](https://crates.io/crates/cuengine). Each
vault's config is a CUE module kept in the vault, encrypted like everything
else, and edited in a local working copy with `dern pull` and `dern push`.

> **Status:** prototype. The cryptography has not been reviewed. Spaces itself
> entered public beta on 1 December 2026. Do not store real secrets in it yet.

## Cryptography

Dern uses no classical signatures, and only hybrid key exchange.

| Purpose | Primitive |
| --- | --- |
| Signatures (root, devices, every record) | ML-DSA-65 (FIPS 204), context `dern/v1` |
| Key encapsulation (envelopes, pairing, bundles) | X-Wing: ML-KEM-768 + X25519 (draft-06), then HKDF-SHA256 and ChaCha20-Poly1305 |
| Item and vault-name encryption | XChaCha20-Poly1305 with 256-bit keys derived by HKDF-SHA256 |
| Local keyring | Argon2id (64 MiB, t=3), then XChaCha20-Poly1305; or, on Android, a random key wrapped by the Keystore (AES-256-GCM), then XChaCha20-Poly1305 |
| Local database | Turso native encryption, AEGIS-256 |
| Pairing authentication | HMAC-SHA256 keyed by a 256-bit secret carried in the ticket |

atproto's own authentication is classical: session JWTs, P-256 space
credentials and repo commit signatures, and so is TLS. Dern does not rely on
any of them for confidentiality or integrity. Everything that reaches a PDS,
pairing messages included, is already sealed, signed or MACed with the keys
above. A quantum attacker who breaks the transport
learns metadata, not secrets.

## Architecture

The design is hexagonal. `dern-core` is sans-IO: pure domain logic, state
machines, and ports (traits). The other crates are adapters.

```text
                ┌──────────────────────────── dern (CLI) ───────────────────────────┐
                │  clap commands → Engine<AtprotoNetwork, TursoTrustStore, Clock>   │
                └──────┬──────────────────────┬───────────────────────┬─────────────┘
                       │                      │                       │
          ┌────────────▼─────────┐  ┌─────────▼──────────┐  ┌─────────▼──────────┐
          │     dern-atproto     │  │     dern-store     │  │    dern-pairing    │
          │ Directory, Publisher,│  │ TrustStore (Turso),│  │ PairingChannel     │
          │ VaultTransport (PDS, │  │ Keyring +          │  │ (PDS mailbox /     │
          │ spaces, credentials) │  │ KeyProtector       │  │ memory), drivers   │
          └────────────┬─────────┘  └─────────┬──────────┘  └─────────┬──────────┘
                       └──────────────────────┼───────────────────────┘
                                   ┌──────────▼───────────┐
                                   │      dern-core       │
                                   │ ports · engine · FSMs│
                                   │ crypto · records     │
                                   └──────────────────────┘
```

`dern-cue` sits beside them: the CUE `Evaluator` and the config working copy.

### Traits (ports)

| Trait | Purpose | Implementations |
| --- | --- | --- |
| `Signer`, `Opener` | Private keys, so hardware-backed keys can be swapped in | `MlDsaKey`, `KemKey` |
| `Directory` | Fetch other accounts' public key material | `AtprotoNetwork`, `MemoryClient` |
| `Publisher` | Write to your public repo | `AtprotoNetwork`, `MemoryClient` |
| `VaultTransport` | Spaces: create, membership, records, snapshots | `AtprotoNetwork`, `MemoryClient` |
| `TrustStore` | Pinned roots, remembered revocations, rollback high-water marks, offline cache | `TursoTrustStore`, `MemoryTrust` |
| `Evaluator` | Validates items against a vault's types and evaluates derived fields and `env` | `CueEvaluator`, `PassThrough` |
| `Clock` | Time | `SystemClock` |
| `KeyProtector` | Seals the keyring at rest | `PassphraseProtector`, `DeviceKeyProtector` |
| `PairingMailbox` | A private space on your PDS where two of your devices leave pairing messages | `AtprotoNetwork`, `MemoryClient` |
| `PairingChannel` | Moves pairing messages | `MailboxChannel`, `MemoryChannel` |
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
| `pairing::Joiner` | Start → AwaitingChallenge → AwaitingWelcome → Enrolled \| Failed |
| `rotation::Rotation` | Planned → RevokingAccess → WrappingKeys → Reencrypting → Activating → Done |
| `device::DeviceState` | Fresh → Pairing → Active → Revoked |

Rotation is ordered so readers never see a half-rotated vault. The new epoch's
envelopes and re-encrypted items are written first. Only then does one
membership entry activate the epoch.

### Recovery kit and account keys

`dern init` prints a recovery kit: 256 random bits as `DERN-xxxx-…`. The
account's root key (which certifies and revokes devices) and account key
(which receives a copy of every vault key) are derived from it with
HKDF-SHA256. No device stores them, and pairing never sends them.

So a stolen laptop holds only its own device keys. Only the root key
revokes, so a stolen device cannot revoke yours. The kit is needed for
`dern device revoke` and `dern recover`. Recovery derives the account keys,
checks them against your published root, enrols the new device and opens
every vault through the envelopes wrapped to the account key.

Adding a device does not need the kit. Any enrolled full device can vouch
for a new one: it signs the new device's certificate with its own key and
sends the certificates above it, so the joiner can check the chain back to
the root it was told to trust. A certificate counts only while its issuer
counts, and machines never vouch. Revoking a device therefore also revokes
every device it added, directly or through others, whenever those were
signed, so a stolen device cannot keep adding devices once it is revoked.
`dern device revoke` lists what went with it, and refuses to revoke the
device that added the one you are using (revoke it from another device).
`dern device add --kit` certifies with the root key instead, giving a device
that survives the revocation of any other.

### Pairing

One device shows a QR code (and the same `dernpair:` ticket as text), and
the other scans or pastes it. Either side can show it: `dern device join`
and `dern device add` each show one when given no ticket, and the app scans
or shows one. The ticket holds only a random 256-bit secret. Both devices
are signed in to the same account, so they meet in a private space
(`academy.rawkode.dern.pairing`) on its PDS, named by a value derived from
the secret, and exchange four messages there:

1. the new device's public keys;
2. a fresh nonce from the enrolled device;
3. after its user compares the 8-digit code shown on both screens, the new
   device's certificate and the chain above it;
4. the new device's acknowledgement.

Every message carries an HMAC keyed by the secret, so the PDS can drop or
delay messages but cannot forge or swap them, and the code comparison
catches anyone who copied the ticket. No secret travels: the PDS learns the
new device's public keys, which its certificate publishes anyway. The
enrolled device deletes the space when pairing ends. Older Dern sign-ins
lack the pairing scope, so run `dern login` again if pairing is refused.

`dern init` is only for an account that has never used Dern. It first fetches
the account's records and refuses if a root, device or revocation is already
published, because a new root would cut off every device, pinned fingerprint
and the old kit. On another device use `dern device join`; if every device is
lost, use `dern recover`. This check guards against mistakes, not a hostile
PDS: one that hides the records can make an account look new, but devices that
pinned the old root will then refuse the new one.

The kit is shown before anything is published, and `init` does not finish
until you type its last group back. If you give up, nothing was written, and
the next `dern init` makes a new kit. `dern kit verify` checks a kit against
the published root at any time.

### Trust model

Dern treats everything a PDS returns as untrusted. The rules below are what
`view::build` enforces; `tests/` and `specs/` check them.

- **Accounts.** The root key (ML-DSA-65) certifies devices. A root key is
  pinned only once you confirm its fingerprint against the other person's
  `dern anchor`, and a pinned key that changes is refused. Sharing asks you to
  confirm the recipient; joining asks you to confirm the vault's authority
  (or takes `--trust <did>#<fingerprint>`). Answering no pins nothing. A vault
  whose authority you have not confirmed does not open, keys are never
  wrapped to an unconfirmed account, and other members are verified but not
  pinned, so `dern vault members` marks them unconfirmed. A new or recovered
  device starts with only its own account confirmed. Revocations of a
  confirmed account are remembered, so a PDS that later hides one changes
  nothing.
- **Membership.** Membership is a hash-chained log, and only the space
  authority's devices sign it. Co-owners may wrap keys for others but cannot
  change membership, so a removed co-owner cannot fork the log. Entries are
  read only from their author's repo, and their members must be strictly
  sorted by DID. Invalid ones are dropped with a warning, so a writer cannot
  break a vault by planting junk. An entry from a device revoked since still
  counts once an entry from an active device chains over it, so revoking the
  device that created a vault does not lock out devices paired later; a
  revoked device cannot extend the log. Two valid entries at one position
  are a fork between the authority's own devices: the branch this device saw
  before wins, otherwise the branch the authority extended furthest, then the
  higher digest, so every reader resolves a race alike.
- **Epochs.** Removing a member or lowering their role starts a new epoch
  with a new key. A demoted writer keeps the old key, so without the rotation
  they could keep writing.
- **Grants that expire.** `--ttl` records an expiry in the membership entry.
  `dern vault sweep` (from cron, say) removes expired members and rotates.
- **Envelopes.** An envelope counts only if a certified device of a member
  wrapped it, in that member's own repo. Wrapping for someone else requires
  an owner. If that device has since been revoked, the key it wrapped is used
  only if it opens the vault name the log encrypted under that epoch, and an
  owner wraps the key again from an active device.
- **Items.** A version is accepted only if all of these hold:
  - it is in its author's own repo;
  - it is signed by a certified device of the author;
  - the author could write during its epoch;
  - it is encrypted under the current epoch;
  - it chains to version − 1 by digest (owners may re-base, as rotation
    does), and is below 2⁴⁸, so nobody can jump an item to the limit;
  - its device is unrevoked, or it is exactly the version this device
    already accepted.
- **Item types.** An item's type must be a CUE definition name (`#Name`) or
  one of Dern's internal types, checked whenever an item is read, not only
  when it is typed. An item with any other type is dropped with a warning,
  so a writer cannot use the type to inject CUE (into `env`, say). Item
  names and fields reach CUE only as string literals.
- **Config and links.** Only owners' config versions count. A shared item's
  link is followed only if an owner wrote it and it points into a vault that
  owner is the authority of, and links never chain.
- **Rollback.** Each device stores, per item, the version, epoch and digest it
  accepted, and the head of the membership log. An older item, or a different
  record at the same version that is neither newer-epoch nor the higher
  digest of a race, is refused. A missing item is a warning: hiding data is
  always possible for a host.
- **Syncing and the local copy.** A sync lists again only the repos whose
  revision (from `listWriters`, or `getLatestCommit` for the device's own
  repo) changed since the cached snapshot, and reuses the rest. A host that
  reports an old revision can hide a change this way, which it could do
  anyway by serving old records, but it cannot forge one: every snapshot,
  reused repos included, is verified in full. The snapshot and the
  accounts' published records are cached in the encrypted database only
  after they verify and the high-water marks they set are saved. The app
  opens vaults from that cache (or from views kept in memory while
  unlocked) and syncs in the background; a cached copy is verified again
  against the pinned roots and the marks each time it is opened, and one
  that fails is ignored in favour of a sync. Writes always sync first.
- **Environment.** Only owners choose variable names: `dern run` and
  bundles export the config's `env` (configs come only from owners) or,
  without one, the fields of `#Env` items whose latest version an owner
  wrote. A writer's `#Env` item is not exported, so a vault with no config
  and no owner-written `#Env` item exports nothing. As a second layer,
  `dern run` strips every `DERN_*` variable from the child and refuses names
  that are not plain identifiers or that change how programs find or load
  code, configuration, certificates or proxies (`PATH`, `HOME`, `LD_*`,
  `GIT_*`, `SSH_*`, `PYTHON*`, `NODE_OPTIONS`, `HTTPS_PROXY`,
  `SSL_CERT_FILE`, …). `--clean` starts the child with only the vault's
  variables and `PATH`.
- **Machines.** Bundles come only from full devices, live one hour by
  default (a week at most), and a machine binds to the first vault it takes a
  bundle from and refuses any bundle older than the last one it applied.
  Machine key files are created `0600` and never overwritten.
- **Metadata.** Item names, fields and vault names are encrypted. Plaintexts
  are padded to 256 B / 1 KiB / 4 KiB / 16 KiB / 64 KiB. Operators still see
  member DIDs, record counts and timing.

### Types, interpolation and the working copy

A vault's config is a CUE module (package `vault`): its types, and
optionally an `env` mapping for `dern run` and bundles. Items are unified
with their type when written and when read, so a `#Login` without a password
is refused and a `#Database` derives its `url`:

```cue
#Database: {
	user:     string & !=""
	password: string & !=""
	host:     string & !=""
	port:     *"5432" | =~"^[0-9]{1,5}$"
	name:     string & !=""
	scheme:   *"postgres" | "mysql" | "mongodb"
	url:      "\(scheme)://\(user):\(password)@\(host):\(port)/\(name)"
}

env: DATABASE_URL: items.db.url
```

Core types (`#Secret`, `#Login`, `#Note`, `#Env`, `#ApiKey`, `#Database`,
`#SshKey`, `#CreditCard`, `#Passport`, `#DrivingLicence`) are optional:
`dern init --core-types all|none|Login,Passport,…`. Your own types go next to
them, and because the config is an ordinary CUE module, types can be imported
from a CUE registry by adding a dependency to `cue.mod/module.cue`.

The working copy holds config only, never secret values. `dern init` writes
it (default `./dern`, one directory per vault). Edit it, then `dern push`:
each push is checked against every item already in the vault, and refused if
someone else pushed since your last `dern pull`. Secret values are only ever
decrypted in memory. Values reach CUE as escaped string literals, so a value
like `\(…)` is data, not an interpolation.

### Records

Records use the `academy.rawkode.dern.*` namespace, with schemas in
[`lexicons/`](lexicons/). The NSID authority is `dern.rawkode.academy`, so
`_lexicon.dern.rawkode.academy` in DNS points lexicon resolution at the
repo that publishes the schemas. `vault.json` declares the space type and its
collections. `scripts/publish-lexicons.sh` writes the schemas as
`com.atproto.lexicon.schema` records.

| Collection | Where | Content |
| --- | --- | --- |
| `.root` | public repo | Root key, account key |
| `.device` / `.revocation` | public repo | Device certificates and revocations |
| `.meta` | space | Membership log entry, with the vault name encrypted |
| `.envelope` | space | Vault key sealed to one device or account key |
| `.item` | space | One encrypted, signed item version: an item, the vault's config (`dern.config`) or a shared item's link (`dern.link`) |

## Using the CLI

Build with Cargo (needs Rust and Go, because `cuengine` compiles CUE's Go
evaluator), or with Nix, which brings both:

```sh
cargo build --release          # or: nix build (binary in ./result/bin/dern)
export DERN_HANDLE=you.example.com

dern init --device-name laptop --dir ~/dern   # signs in with OAuth in your browser;
                                              # new accounts only: shows your recovery kit,
                                              # asks for its last group, prints your trust anchor
dern kit verify                               # checks a kit (DERN_RECOVERY_KIT, or asked for)
dern item set Personal github -t '#Login' -f username=you -f password=-
dern item get Personal github --field password
dern types                                    # the built-in core types

# Your own type: edit the working copy, then push.
$EDITOR ~/dern/personal/wifi.cue              # #Wifi: { ssid: string, password: string }
dern push
dern item set Personal home -t '#Wifi' -f ssid=home -f password=-

dern vault create api-prod                    # starts with your personal vault's types
dern pull                                     # adds ~/dern/api-prod/; define env there
dern item set api-prod db -t '#Database' -f user=app -f password=- -f host=db -f name=prod
dern run --vault api-prod -- ./server

dern vault share api-prod alice.example.com --role writer --ttl 30d
dern vault join at:space/did:plc:.../academy.rawkode.dern.vault/... --trust did:plc:...#<fingerprint>    # on alice's side
dern vault sweep                              # removes expired grants, rotating keys
dern vault unshare api-prod alice.example.com # rotates the key
dern item share Personal netflix bob.example.com --ttl 7d                # one item

# Pairing: one side shows a QR code and ticket, the other uses it; compare codes.
dern device join --name laptop                # new device shows a code...
dern device add -                             # ...an enrolled device pastes it (--kit to use the kit)
dern device add                               # or the enrolled device shows one...
dern device join --name laptop --ticket -     # ...and the new device pastes it
dern device list
dern device revoke <id>                       # needs the kit
dern login                                    # approve Dern again when the session ends

# Machines: no atproto account, just a key pair and a trust anchor.
dern machine keygen --out machine.key                                  # on the machine
dern machine bundle api-prod --to dern-machine:... --out bundle.json   # on your laptop
dern machine run --key machine.key --bundle bundle.json --trust "$(dern anchor)" -- ./server
```

`DERN_PASSPHRASE` unlocks the keyring non-interactively, and
`DERN_RECOVERY_KIT` supplies the kit. `DERN_HOME` moves the state directory,
which defaults to `~/.dern`.

### Signing in

Any PDS with atproto spaces works: the spaces public beta (December 2026) is
on by default in the reference PDS and on Bluesky's hosts. Spaces refuse
app-password tokens, so Dern signs in with atproto OAuth. `dern init`,
`dern recover`, `dern device join` and `dern login` print a link (and try to
open it) where you approve Dern on your PDS; the code comes back to a
listener on `127.0.0.1`. Dern is a loopback client, so nothing needs hosting.
The handle resolves over HTTPS, through `--pds` if given, or through the
public Bluesky resolver for DNS handles.

Dern asks only for its own public records (`repo:academy.rawkode.dern.root`,
`.device`, `.revocation`) and for Dern vaults
(`space:academy.rawkode.dern.vault`, any authority, its three collections,
create and update). The tokens are DPoP-bound; the refresh token and the
DPoP key live in the passphrase-protected keyring. Set `DERN_NO_BROWSER` to
only print the link, for example over SSH with the port forwarded.

`--password` (`DERN_PASSWORD`) signs in with the account password instead.
It exists for the devnet and should not be used with a real account: it
grants Dern everything the account can do.

### The Android app

`android/` is a prototype Android app for a phone that joins an account
already set up with the CLI. It is a Kotlin and Compose UI over
`crates/dern-mobile`, which UniFFI binds. The phone:

- signs in with OAuth in the phone's browser, through the same loopback
  redirect as the CLI;
- enrols by pairing, scanning the QR code `dern device add` shows or
  showing one for an enrolled device to scan, then comparing the pairing
  code; or with the recovery kit;
- adds other devices from the Account screen, vouching for them itself;
- seals its keyring with a random key wrapped by an Android Keystore key
  (in StrongBox where the phone has one), so it unlocks with the fingerprint
  or the screen lock. Each use of the Keystore key needs a fresh check, and
  it only works while the phone is unlocked. Dern's own keys are
  post-quantum, which the secure hardware does not support, so the Keystore
  guards the key that seals them rather than holding them itself. A phone
  without a screen lock uses a passphrase instead, and the Account screen
  switches between the two. Removing the screen lock destroys the Keystore
  key, and the phone must then be set up again. The keyring is kept out of
  backups and device transfers, and the app locks after five minutes in the
  background;
- lists vaults and items (with search), and shows or copies fields. It
  shows the vaults as last synced at once, then syncs them all in parallel
  in the background; pulling down syncs again. A
  login's `totp` field (an `otpauth://totp/` URI or a base32 secret) shows
  its current one-time code. Screenshots are
  blocked, and copied secrets are marked sensitive and cleared after a minute.
- creates, edits and deletes items. The editor offers the vault's item
  types with their fields, masks secret fields and generates passwords.
  Writes go through the same engine as the CLI, so the vault's CUE config
  must accept them.
- creates vaults, joins vaults shared with it, shares vaults and single
  items with a role and an optional expiry, lists members, removes them,
  removes expired members and rotates keys. Before a key is wrapped to an
  account, or a vault's owner is trusted, the app shows that account's
  fingerprint to compare out of band, as the CLI does; the engine refuses
  unconfirmed accounts.
- fills logins in other apps and in browsers as an Android autofill
  service, and offers to save new ones. On Android 11 and later the
  logins show as suggestions in the keyboard (inline suggestions), with a
  dropdown under the field where the keyboard has none. It also fills
  one-time code fields from a login's TOTP secret, and on sign-up forms
  offers a generated password and the email addresses it already holds. A web page is offered logins whose
  `url` has its host or a parent of it (ignoring `www.`); an app only those
  whose `url` is `androidapp://<package>`, since any app can claim any
  package name. No secret leaves Dern until the user picks a login, and a
  locked Dern asks to be unlocked first. The one value offered before a
  pick is a newly generated password. Dern locks five minutes after its
  last screen leaves the foreground. Turn it on from Account.

Items are evaluated against their vault's CUE config, as in the CLI, so
they show the fields their type derives. Go cannot build the static archive
that cuengine normally links for Android, so `scripts/android.sh` builds
cuengine's Go bridge as a shared library, `libcue_bridge_android.so`, which
`dern-mobile` links and the APK ships.

`scripts/android.sh` builds a debug APK (arm64 only). It needs the Android
SDK and NDK, Go 1.25, `jq`, `cargo-ndk`, JDK 17 and Gradle 8.14. The `dern-android`
workflow builds it on every change to the crates it uses and uploads it as
the `dern-android-debug-apk` artifact. Debug builds are signed with a
throwaway key, so uninstall the app before installing a newer build.

## Testing

```sh
cargo test --workspace     # unit, scenario and property tests on in-memory ports
scripts/quint.sh           # Quint models of membership, pairing and rollback (see specs/)
scripts/fuzz.sh 120 view   # also: parsers, pairing, bundle, items; all by default
```

Dern lives in `projects/dern` of the Rawkode Academy monorepo. `nix develop`
there gives Rust, Go, Node and the other tools, and the same checks run as
cuenv tasks (`cuenv task test`, `cuenv task quint` and so on; see
[AGENTS.md](AGENTS.md)).

Testing is layered:

- **Scenarios** (`engine/tests.rs`) run the use cases against an in-memory
  network that can be made malicious: it tampers with records, hides them,
  or serves removed members' repos and accepts any write. They cover each
  finding of the security review.
- **Properties** (`proptest`) cover every parser, the transcript encoding,
  every cryptographic round trip and tamper check, item padding, order
  independence of the membership log, the device lifecycle, CUE escaping, and
  a host serving any subset of a vault's records.
- **Fuzzing** (`cargo-fuzz`, `fuzz/`) drives the parsers, the pairing state
  machines, bundle opening, `view::build` over a real vault whose records
  are dropped, moved, renumbered and corrupted, and CUE evaluation of items
  a malicious writer chose.
- **Models** (Quint, `specs/`) check the protocols where interleavings
  matter. Each has a deliberately broken variant or witness that must fail.

There is also a local atproto network: a PLC directory plus two PDSes with
spaces, from `@atproto/dev-env`. Node 24 or later is required.

```sh
(cd devnet && npm install && npm start) &   # writes devnet/devnet.json
DERN_DEVNET=$PWD/devnet/devnet.json cargo test -p dern-atproto --test devnet -- --nocapture
cargo build -p dern && scripts/e2e.sh devnet/devnet.json
node scripts/oauth-e2e.mjs devnet/devnet.json   # OAuth sign-in in a headless browser
```

`scripts/devnet.sh` (`cuenv task devnet`) does all of this, restarting the
devnet between the tests and the walkthrough.

`scripts/e2e.sh` drives the CLI through the full story on those PDSes:

1. Init with chosen core types and a working copy.
2. Typed items, refused when invalid; a custom type pushed from the working
   copy; a derived field.
3. A team vault with `env` defined in CUE, and `dern run`, which does not
   pass the passphrase on.
4. Sharing with an account on the other PDS after a fingerprint check, and
   joining only with the owner's fingerprint.
5. Sharing one item for 15 seconds, then sweeping it away.
6. Pairing a second device through the PDS: the laptop vouches for it, no kit.
7. A machine bundle, and a refused replay of an older one.
8. Revoking the phone, and removing the other account.
9. Recovery on a fresh device from the kit.

## Style

Formatting is rustfmt's defaults, with a maximum line width of 100. Linting is
`clippy::pedantic` plus `missing_docs` and `unsafe_code = "forbid"`. The public
API follows the Rust API Guidelines.

Google doesn't publish a standalone Rust style guide. Its public Rust guidance
(Comprehensive Rust, the Android and Chromium Rust docs) defers to rustfmt,
clippy and those API guidelines, so this setup follows that.

## Known gaps

- **Login.** OAuth sessions for a loopback client last two weeks, after
  which `dern login` asks for approval again. Refresh tokens are single use,
  so two `dern` processes refreshing at the same moment can end the session.
  Dern asks for explicit scopes rather than a published permission set, so
  sign-in works whether or not the lexicons resolve.
- **Joining shared vaults.** Readers find a shared vault with `dern vault join
  <ref>`. A space only appears in `listSpaces` once you have written to it.
  A new or recovered device has to join other people's vaults again, and an
  owner rotating from one has to confirm members again (re-run `dern vault
  share` with the same role).
- **Expiry needs a sweep.** A grant ends when an owner runs `dern vault
  sweep`, not at the instant it expires. Readers' clients do not enforce it.
- **Resuming rotation.** If the process dies mid-rotation, the state machine
  can't resume; run `dern vault rotate`. A write that races a rotation, made
  under the old epoch after re-encryption, is lost.
- **Revocation scope.** Revoking a device rotates only the vaults you own.
  It also revokes the devices it added; re-add any you still want from a
  device that stays.
  Owners of vaults shared with you must rotate those themselves. Machines
  cannot see revocations at all, hence short bundle lifetimes.
- **CUE registry imports** need the module cache or network at evaluation
  time, and evaluation runs Go (cuengine) in-process.
- **Clients.** The Android app is arm64 only (see above).
  There are no browser extension or iOS clients.
- **Review.** There has been an internal review, not an external
  cryptographic one, and no key-transparency log for root keys beyond
  trust-on-first-use pinning with a fingerprint check.

## Licence

Dern is licensed under the GNU Affero General Public License v3.0 or later.
See [LICENSE](LICENSE).
