# Dern

Dern (Scots for *secret* or *hidden*) is a prototype password and secrets
manager. It is end-to-end encrypted with post-quantum cryptography and uses
[atproto spaces](https://atproto.com/guides/spaces) for identity, sharing and
sync.

It covers both individual and team workflows:

- **Individual:** personal and shared vaults on your PDS, 21 built-in typed
  item schemas (logins, passkeys, TOTP, cards, passports, SSH keys and custom
  CUE types), QR device pairing through your PDS, WebAuthn PRF account
  recovery, Watchtower audits, migration
  importers and encrypted `.dern-backup` archives.
- **Team and developer:** role-based shared vaults (`reader`, `writer`,
  `owner`) with expiring grants, single-item sharing, crash-resumable key
  rotation, `dern read` / `dern inject` / `dern run` secret injection, scoped
  shell plugins, OpenSSH `SSH_AUTH_SOCK` + Git `SSHSIG` signing, Travel Mode,
  signed hash-chained audit logs, GF(256) Shamir M-of-N recovery shares,
  sealed machine bundles, and OIDC workload identity / Kubernetes External
  Secrets helpers.

Item types and environments are defined in [CUE](https://cuelang.org) and
evaluated purely in memory by [rscue](https://github.com/rawkode/rscue), a
pure-Rust CUE evaluator, over a read-only in-memory file system, so plaintext
vault secrets never touch disk.
Each vault's config is a CUE module kept encrypted in the vault and edited in a
local working copy with `dern pull` and `dern push`.

> **Status:** prototype. The cryptography has not undergone an external
> third-party audit. Do not store high-value production secrets in it yet.

Read the [passkey recovery guide](docs/passkey-recovery.md) before setup.
Use synthetic data only. Provider sync and physical keys still need verification.

See [THREAT_MODEL.md](THREAT_MODEL.md) for what Dern protects and from whom,
[SECURITY.md](SECURITY.md) to report a vulnerability, and
[docs/security-design.md](docs/security-design.md) for the full cryptographic
specification. [specs/README.md](specs/README.md) covers the Quint protocol
models.

## Cryptography

Dern uses no classical signatures and only hybrid post-quantum key exchange
for its own protocol layer:

| Purpose | Primitive |
| --- | --- |
| Signatures (root, devices, records, audit log, shares) | ML-DSA-65 (FIPS 204), hedged/randomised in production, context `dern/v1` |
| Key encapsulation (envelopes, pairing, bundles, shares) | X-Wing: ML-KEM-768 + X25519 (draft-06) + HKDF-SHA256 + ChaCha20-Poly1305 / XChaCha20-Poly1305 |
| Item, vault-name and attachment encryption | XChaCha20-Poly1305 with 256-bit keys (HKDF-SHA256); 64 KiB padded blob chunks |
| Account recovery | One signed set of independent WebAuthn PRF envelopes using XChaCha20-Poly1305 |
| Local keyring | Argon2id (`64 MiB`, `t=3`, `p=1`) + XChaCha20-Poly1305; or hardware-wrapped key (Android Keystore AES-256-GCM / Apple Secure Enclave / OS keychain / FIDO2 `hmac-secret`) |
| Local database | Turso native encryption (AEGIS-256) + schema v4 application-layer XChaCha20-Poly1305 column AEAD |
| Pairing & Native Messaging transport | XChaCha20-Poly1305 AEAD keyed via HKDF-SHA256 (AAD binds session/direction/sequence) |

atproto's own authentication is classical (session JWTs, P-256 space
credentials, repo commit signatures, TLS). Dern does not rely on any of them
for confidentiality or integrity: every record, pairing message and attachment
reaching a PDS is sealed or signed with the keys above.

## Architecture

The design is hexagonal. `dern-core` is sans-IO (pure domain logic, state
machines and narrow `TrustStore` sub-trait ports); the remaining 10 workspace
crates are adapters, bridges, engines and clients, alongside four platform
apps (`apps/desktop`, `apps/extension`, `apps/android`, `ios/`).

```text
          ┌───────────────── dern (CLI) / desktop / extension / android / ios ──────────────────┐
          │      clap CLI · Tauri v2 · MV3 + dern-nmh · Kotlin Compose · SwiftUI/DernKit        │
          └──────┬──────────────────────┬───────────────────────┬───────────────────────┬───────┘
                 │                      │                       │                       │
     ┌───────────▼──────────┐ ┌─────────▼──────────┐ ┌──────────▼─────────┐ ┌───────────▼──────────┐
     │     dern-atproto     │ │     dern-store     │ │    dern-pairing    │ │      dern-agent      │
     │ Directory, Publisher,│ │ Keyring (v3),      │ │ MailboxChannel,    │ │ IPC daemon, SSH/Git, │
     │ VaultTransport, OAuth│ │ TursoTrustStore    │ │ Sponsor / Joiner   │ │ OS protectors, NMH,  │
     │ DPoP, Jetstream, SSRF│ │ (AEGIS-256 + v4)   │ │ drivers, tickets   │ │ ConcealedClipboard   │
     └───────────┬──────────┘ └─────────┬──────────┘ └──────────┬─────────┘ └───────────┬──────────┘
                 └──────────────────────┴───────────────────────┴───────────────────────┘
                                                │
                                    ┌───────────▼───────────┐
                                    │       dern-core       │
                                    │ crypto · PRF  · ports │
                                    │ engine/* · view · FSMs│
                                    └───────────┬───────────┘
                                                │
           ┌────────────────────┬───────────────┼───────────────────┬────────────────────┐
           ▼                    ▼               ▼                   ▼                    ▼
     dern-cue             dern-watchtower  dern-import        dern-mobile          fuzz/ & specs/
  rscue (pure Rust)       HIBP k-Anon,     1Password, BW,     UniFFI `DernClient`  8 fuzz targets,
  in-memory overlay       reuse HMAC,      keepass KDBX,      (Android, iOS &      6 Quint models
  (no disk, no network)   2FA/passkeys     CSV/CXF/`.dern-backup` & iOS via FFI)  (run + verify)
```

### Workspace Crates (11)

| Crate | Path | Responsibility |
| --- | --- | --- |
| `dern-core` | `crates/dern-core` | Sans-IO domain model, PQ crypto, `Transcript`, WebAuthn PRF recovery, record types, pure `StateMachine`s (`pairing`, `rotation`, `device`), narrow `TrustStore` sub-trait `ports` (`PinStore`, `RollbackStore`, `VaultCacheStore`, `OutboxStore`, `RotationStore`, `GeneratorHistoryStore`, `TravelStore`), split `engine/*`, `view::build` / `view::build_scoped`, `bundle` + `env_policy`, `blob`, `passkey` (`ML-DSA-44/65/87`, `ES256`, `EdDSA`, `RS256` import via `ciborium`/`coset`/`pkcs8`/`passkey-authenticator`), `totp` (`totp-rs`), `export_auth` (`ExportAuthorization`), `generate`, `travel`, `audit_log`, `shamir` (`vsss-rs`), `workload` |
| `dern-store` | `crates/dern-store` | `Keyring` (v3 multi-account, `fd-lock`, `O_NOFOLLOW`, `0600` atomic write) with `PassphraseProtector` / `DeviceKeyProtector`; `TursoTrustStore` (Turso AEGIS-256 + schema v4 XChaCha20-Poly1305 column AEAD) |
| `dern-atproto` | `crates/dern-atproto` | PDS adapter: `AtprotoNetwork`, `Session`, loopback OAuth (`PAR`, `PKCE S256`, `ES256 DPoP`, singleflight refresh), `PlcResolver` (`did:plc:` / `did:web:`), identity space reads, writes and read grants, RFC 9421 `SpaceCredentials`, SSRF guards, Jetstream `EventStream`, PDS purge inventory/reset |
| `dern-pairing` | `crates/dern-pairing` | `PairingChannel` (`MailboxChannel` / `MemoryChannel`), `SponsorHooks` / `JoinerHooks`, `drive_sponsor` / `drive_joiner`, and `PairingTicket` (`dernpair:...` + QR) |
| `dern-cue` | `crates/dern-cue` | `CueEvaluator` on [rscue](https://github.com/rawkode/rscue) (pure Rust, pinned git rev) over a wiped-on-drop in-memory file system; refuses registry dependencies, enforces source size, timeout/output/depth/node budgets and refuses a config's new evaluations while its timed-out ones still run (with a process-wide backstop); 21 optional built-in `core_types`, `redact_secrets` error scrubbing, and `Workspace` working copy (`pull` / `push`) |
| `dern-agent` | `crates/dern-agent` | Unlock daemon (`AgentServer`/`AgentClient`, idle TTL, sleep-jump/OS lock auto-lock, `Zeroize`), OS `KeyProtector`s (macOS Keychain, Linux Secret Service, Windows DPAPI, FIDO2 `hmac-secret`), `ConcealedClipboard`, OpenSSH `SSH_AUTH_SOCK` + Git `SSHSIG` (`ssh-key` 0.7 with `ssh-mldsa44-ed25519`, `ssh-ed25519`, `ecdsa-sha2-nistp256`, explicit `no-rsa` deferral; keys load from OpenSSH and PKCS#8, which is what 1Password exports), and `dern-nmh`; it opens no TCP listener, only local IPC sockets and Native Messaging over standard input and output |
| `dern-session` | `crates/dern-session` | Sans-IO security policy every client shares: boot-clock session deadlines and lock reasons, the lock generation, the wrong-secret limiter, clipboard policy, re-auth tickets, and the secret-field, file-name, website-icon and autofill rules and trusted browsers ([client conformance](docs/client-conformance.md)) |
| `dern-watchtower` | `crates/dern-watchtower` | `WatchtowerEngine`: k-Anonymity HIBP `/range` (`Add-Padding: true`), local password strength scorer, ephemeral `HKDF`/`HMAC-SHA256` reuse detector, `http://` checks, offline `2fa.directory` / `passkeys.directory`, lifecycle alerts, and `WatchtowerDismissal`s |
| `dern-import` | `crates/dern-import` | Importers (`.1pux`, 1P CSV, Bitwarden JSON/CSV, `keepass` `.kdbx` v3/v4 with pre-decryption `ImportLimits`, Apple/Chrome/Edge/Firefox CSV, `.env`, JSON secrets, FIDO CXF), dry-run `ImportPreview` & conflict policies, `.dern-backup` archives, and `ExportAuthorization`-gated plaintext CSV/JSON export (CSV is spreadsheet-safe by default: cells starting with `=`, `+`, `-`, `@`, tab or CR get a leading `'`; `dern export --format plaintext-csv --exact` or `exactCsv: true` on mobile writes exact values for migration) |
| `dern-mobile` | `crates/dern-mobile` | `UniFFI` client (`DernClient`) shared by the Android and iOS apps, evaluating CUE with rscue (pure Rust, no extra native library), supporting PDS purge (`preview_purge_pds*`/`purge_pds*`), shared `dern-core::totp`, and `Protection`-verified `ExportAuthorization` |
| `dern` | `crates/dern-cli` | The `dern` CLI binary (`--home`, `--json`, core-dump suppression, terminal control-char sanitisation, `dern-agent` session reuse, `dern account purge-pds`, `dern agent start`) |

### Client Applications (4)

| Client | Path | Stack & Key Security Properties |
| --- | --- | --- |
| Desktop | `apps/desktop` | Tauri v2 (`src-tauri` + React/TypeScript) with strict `connect-src 'none'` WebView CSP, zero raw secrets crossing WebView IPC, masked inspector fields, `ConcealedClipboard`, SSH algorithm policy feedback, and CUE Studio |
| Browser Extension | `apps/extension` | Manifest V3 (Chromium + Firefox `dern@rawkode.academy`), no host permission by default (popup fills inject on demand under `activeTab`; inline autofill and passkeys are an all-sites opt-in), communicating via `dern-nmh` over ephemeral X-Wing + XChaCha20-Poly1305 + 6-digit SAS, zero secrets in `chrome.storage`, closed Shadow DOM autofill, and `MAIN`-world WebAuthn L3 passkey interception |
| iOS | `ios/` | Native SwiftUI (`DernApp`), `DernKit` framework, and `ASCredentialProviderViewController` (`DernCredentialProvider`) over `DernMobileFFI.xcframework`, Apple Secure Enclave P-256 ECIES (`.biometryCurrentSet`), App Group `NSFileProtectionCompleteUnlessOpen` storage, `Protection`-verified CXF/plaintext export auth, and Danger Zone / fresh-device PDS purge (see [ios/README.md](ios/README.md)) |

### State Machines & Trust Rules

Every multi-step protocol in `dern-core` is a pure `StateMachine` returning
effects for a driver to execute:

| Machine | States |
| --- | --- |
| `pairing::Sponsor` | `AwaitingHello -> AwaitingReveal -> AwaitingApproval -> AwaitingAck -> Done \| Failed` |
| `pairing::Joiner` | `Start -> AwaitingChallenge -> AwaitingApproval -> AwaitingWelcome -> Enrolled \| Failed` |
| `rotation::Rotation` | `Planned -> RevokingAccess -> WrappingKeys -> Reencrypting -> Activating -> Done` |
| `device::DeviceState` | `Fresh -> Pairing -> Active -> Revoked` |

Key trust properties enforced by `view::build` and verified in tests and Quint
specs (see [docs/security-design.md](docs/security-design.md) for details):

- **Account recovery.** Verified credentials unlock the root signing and
  account KEM keys locally for account operations. The local device
  keyring has its own protection. Mobile clients can add or test a recovery
  credential without rotating keys. Removing or replacing one rotates keys
  after verification of the credentials being kept. Update recovery clients
  before relying on a newly added passkey.
- **Private identity.** An account's root, rotations, device certificates
  and revocations live in its own identity space
  (`at:space/<did>/academy.rawkode.dern.identity/self`), not in the public
  repository, so a crawler cannot list who uses Dern or their devices. The
  account lets an account read it only when they confirm each other or share
  a vault, and never lets anyone write. Each change is covered by a signed,
  create-only head that lists the digest of every record standing after it,
  chained to the one before. A device that has pinned an account keeps the
  newest head it accepted and refuses an older one, a different one at the
  same position, a gap, a fork, or a head missing a record it lists, so a
  PDS cannot roll an identity back or hide a revocation once it has been
  seen. Nothing is remembered about an account that is not pinned, so a
  forged identity on first contact cannot block the genuine one. Heads are
  signed only by a full device that counts in the result. There is no DNS
  anchor and no public fallback.
  Before two accounts can confirm each other, each must let the other read
  its identity: `dern contacts verify` does that on both sides,
  `dern anchor --for <account>` does it when handing out a fingerprint, and
  confirming or sharing with an account does it for that account.
- **No silent third-party TOFU.** External accounts require explicit
  out-of-band confirmation (comparing a six-digit code with
  `dern contacts verify`, or the fingerprint from `dern anchor`) before keys
  are wrapped or shared vaults opened; confirmed contacts sync
  encrypted inside `.dern/contacts` / `.dern/index`.
- **Cascading revocation & PDS withholding resistance.** Revoking a device
  transitively revokes every device it vouched for, and observed revocations
  are remembered permanently in `TursoTrustStore`.
- **Root-bound vouching.** A device-vouched certificate names the root key it
  was issued under (`rootKey`) and counts only under that root, so a device
  vouched for before a root rotation cannot come back afterwards, even if a
  PDS hides the revocations. Rotating the root re-certifies every active
  device, vouched ones included, directly under the new root, so after a
  rotation revoking the former voucher no longer revokes them. Certificates
  from before `rootKey` existed still count while they were signed under the
  current root.
- **Authority-only membership log & crash-resumable rotation.** Only the
  vault authority's devices sign `MembershipLog` entries. `Rotation` persists
  plans encrypted in `TursoTrustStore` before each step and performs a
  pre-`Activating` delta re-sync so earlier racing writes are carried over. An
  item saved between that sync and the new entry is written again under the
  new key by the next of the writer's or owner's devices to open the vault,
  and an item the host stops returning is carried over from the copy a device
  keeps. When
  two of the authority's devices change a vault at once, one of them gets a
  conflict error and starts again. A
  non-owner's item that the owner re-encrypts keeps its `origin`, so it still
  counts as the non-owner's for owner-only rules.
- **Rollback, type safety & environment hygiene.** `TursoTrustStore` pins
  monotonic item `(version, epoch, digest)` and `meta_heads` inside AEAD
  column blobs; non-owner items cannot shadow owner items or `.dern/config`;
  malformed non-owner items are quarantined via `evaluate_isolated`; and
  `env_policy` rejects execution-hijacking variables before `exec`.

### Lexicon Records (`academy.rawkode.dern.*`)

Schemas live in [`lexicons/`](lexicons/) (NSID authority
`dern.rawkode.academy`, published via `scripts/publish-lexicons.sh`):

| Collection / Type | Where | Content |
| --- | --- | --- |
| `.identity` | space type | One identity space per account (`literal:self`), readable only by accounts it grants |
| `.root` | identity space | Root ML-DSA-65 and account X-Wing public keys (`rkey = r<digest>`, create-only) |
| `.rootRotation` | identity space | Signed `RootRotationRecord` key transition (`rkey = o<digest>`, create-only) |
| `.device` / `.revocation` | identity space | Device certificates (root or device-vouched) and revocations (`rkey = d<digest>` / `x<digest>`, create-only) |
| `.identityHead` | identity space | Signed head listing the digests of every identity record standing after a change, chained by `prev` (`rkey = h<seq>`, create-only) |
| `.passkeyRecovery` | personal vault | Root-signed PRF envelopes keyed by root digest, with append generations suffixed by slot count |
| `.vault` / `.pairing` | space types | Space declarations for vaults and ephemeral pairing mailboxes |
| `.meta` | vault space | Membership log entry with encrypted vault name (`rkey = s<seq>`) |
| `.envelope` | vault space | Vault key wrapped to one device or account X-Wing key |
| `.item` | vault space | Encrypted, padded (`256 B..256 KiB`), signed item version (or `dern.*` internal) |
| `.blob` | vault space | Encrypted chunked attachment metadata & ATProto blob CID |
| `.index` | personal vault | Encrypted personal account index (vault meta, Travel flags, dismissals) |
| `.invite` | vault space | Encrypted in-app shared-vault invitation metadata |
| `.audit` | vault space | Hash-chained, ML-DSA-65 signed append-only team audit entry (`a<seq>`) |
| `.recoveryShare` | vault space | X-Wing + XChaCha20-Poly1305 wrapped Shamir recovery share |
| `.pairingMessage` | pairing space | AEAD-encrypted pairing message (`Hello`, `Challenge`, `Reveal`, `Welcome`, `Ack`, `Reject`) |
| `.bundle` / `.crl` | file / artifact | Offline machine bundle and signed revocation snapshot (`SignedCrl`) |

## Workflows & CLI Quick-Reference

Build the CLI with Cargo (Rust 1.100 or newer) or Nix:

```sh
cargo build --release          # or: nix build .#dern (./result/bin/dern)
```

Global flags apply to every command: `--home <DIR>` (`DERN_HOME`, default
`~/.dern`) and `--json` (machine-readable output).

### 1. Onboarding, passkeys and accounts

```sh
export DERN_HANDLE=you.example.com

# Use independent USB security keys with user verification and PRF support.
dern init --credentials 2 --device-name laptop --dir ~/dern
dern recover --expected-anchor 'DID#fingerprint' --device-name desktop --dir ~/dern

# Credential & multi-account management
dern passwd                                     # rekey local keyring passphrase
dern account list
dern account current
dern account switch <did-or-label>
dern account remove <did-or-label>              # asks first: deletes this device's keys for it
dern account purge-pds --dry-run                # inspect Dern records/spaces on PDS
dern account purge-pds --confirm <did>          # delete all Dern PDS data (or --handle on fresh device)
dern anchor                                     # print <did>#<fingerprint> trust anchor
dern anchor --for alice.example.com             # ...and let alice read this account's identity
dern contacts list
dern contacts sync
dern contacts verify bob.example.com             # compare a six-digit code; they run it naming you
dern login                                      # re-approve OAuth session (2-week loopback TTL)
```

### 2. Vaults, CUE Schemas, Items, TOTP, Generator & Editing

```sh
dern types                                      # list 21 built-in core CUE types
$EDITOR ~/dern/personal/wifi.cue                # define custom CUE types or env
dern push

dern vault create api-prod                      # inherits personal vault CUE types
dern vault list
dern pull                                       # sync vault CUE modules to working copy
dern sync                                       # sync index, flush outbox, refresh vaults
dern outbox list
dern outbox flush

# Create, read, inspect, search and edit items (note: `set` writes, `get` reads)
dern item list Personal
dern item set Personal github -t '#Login' -f username=you -f password=-
dern item get Personal github --field password
dern item get Personal bank --field 'Security:Memorable word'  # a custom field, by label or Section:Label
dern item edit Personal github --tag dev --favorite --url https://github.com
dern item edit Personal github --editor         # 0600 zero-wiped $EDITOR session
dern item edit Personal github --name GitHub    # same item: keeps its history and attachments
dern item search github

# TOTP & unified generator (password, passphrase, pin, token, ssh)
dern item totp Personal github --watch
dern item generate password --length 24
dern item generate passphrase --words 6 --case title --include-number
dern item generate token --token-format base64url --bytes 32 --prefix dern_
dern item generate ssh --ssh-algorithm ssh-ed25519 --comment "alice@laptop" --save "Git Signing" --vault Personal
dern item generate --list-history               # local Turso v4 encrypted 30-day history

# History, Trash, conflicts & chunked encrypted attachments (max 32 MiB)
dern item history Personal github
dern item restore Personal github 2
dern item trash Personal github
dern item untrash Personal github
dern item trashed Personal
dern item purge Personal github
dern item conflicts Team
dern item resolve Team <item-id>                # or --branch <digest>; edits wait until you choose
dern item attach Personal github ./recovery.txt --mime text/plain
dern item blob list Personal github
dern item download Personal github <blob-id> --out ./restored.txt
dern item detach Personal github <blob-id>

# Sharing & key rotation
dern vault share api-prod alice.example.com --role writer --ttl 30d
dern vault join at:space/did:plc:.../academy.rawkode.dern.vault/... --trust did:plc:...#<fp>
dern vault invite api-prod bob.example.com --role reader
dern vault invite-link api-prod
dern vault join-link "dern://join/..."
dern vault invites
dern vault members api-prod
dern vault sweep --auto                         # remove expired grants & rotate for revoked devices and replaced account keys
dern vault unshare api-prod alice.example.com
dern vault rotate api-prod
dern vault compact api-prod --retention 30d
dern item share Personal netflix bob.example.com --ttl 7d
```

When two writers in a shared vault save the same version of an item, both
branches are kept and `dern item list` marks the item `[conflict]`. Until
someone picks a branch with `dern item resolve`, Dern refuses ordinary edits,
trash and favourite changes to that item on every client, so no edit can
quietly bury the other branch. Writes from two devices of one account never
conflict: the second lands on top of the first, and both stay in the history.
A key rotation keeps an open conflict open.

`dern vault compact` deletes old versions, but keeps a small record that an
item was deleted, so an old copy in another member's repo cannot bring it back.

### 3. Secret References, Injection, `run`, Plugins & Completions

```sh
# Strict URI references (`dern://<vault>/<item>/<field>[#section][?attribute=totp|otp|password|username|notes]`)
dern read "dern://Personal/github/password" -n
dern read "dern://Personal/github?attribute=totp" --out-file ./otp.txt

# Render templates (auto, raw, env, yaml, json, toml)
dern inject -i config.yaml.tpl -o config.yaml --format yaml

# Run subprocesses with CUE `env`, `.env` references and stdout/stderr secret masking
dern run --vault api-prod --env-file .env --env API_KEY=dern://Prod/Stripe/key --clean -- ./server

# Scoped shell plugins (`aws`, `gh`, `stripe`)
dern plugin init aws --vault Prod --item AWS --shell-alias
dern plugin run aws -- sts get-caller-identity

# Shell completions (`bash`, `zsh`, `fish`, `powershell`)
dern completions zsh > ~/.zfunc/_dern
```

### 4. Watchtower Audits, Importers & Encrypted Backups

```sh
# Watchtower: local checks by default; `--online-breach` opts into k-Anonymity HIBP
dern audit
dern audit --online-breach --fail-on high --json

# Importers (auto-detects 1pux, 1p-csv, bitwarden-json/csv, kdbx, browser CSVs, dotenv, json, cxf, dern-backup)
# An item another manager exported that a vault's type refuses (such as a login
# without a password) is kept as a #Note holding every value, with a warning.
dern import ./export.1pux --dry-run
dern import ./vault.kdbx --keyfile ./db.key --on-conflict merge
dern import ./.env --vault api-prod --on-conflict skip

# Encrypted portable `.dern-backup` archives (Argon2id + XChaCha20-Poly1305), up to
# 512 MiB; use --vault to back up one vault at a time. Phones restore up to 64 MiB.
dern export -o ./backup.dern-backup --format dern-backup
# Unencrypted CSV/JSON and FIDO CXF exports require keyring re-auth + explicit risk acknowledgement
dern export -o ./passkeys.cxf.json --format cxf --acknowledge-risk
```

A 1Password login that signs in with another account, such as GitHub or
Google, becomes an `#SsoLogin`, which names the provider and needs no
password. A vault whose own types predate `#SsoLogin` keeps it as a note.

The same import can be run again, or a newer export of the same accounts
imported into the same vault. The prompt offers the vault used last time. An item that changed in the source since it was
imported is updated in place, and one that did not is left alone, so edits
made in Dern stay. `--on-conflict skip` and `overwrite` apply to these items
too.

An export of another password manager or a browser asks where each vault in it
goes: a new vault or one you have. On a terminal `dern import` asks unless
`--vault` or `--destination` already says, and scripts keep the automatic
choice described below. A new vault whose name is taken gets the suffix
`(imported)`. Items are written in atomic batches of up to 100. A PDS still
limits how many records an account may write (about 1,600 new items an hour by
default); an import that is stopped by it can be run again and continues where
it left off.

For an existing vault, supply its exact `at:space/…` reference with
`dern import --destination`. Only your own sole-member Personal vault can
be selected automatically among existing vaults. Sharing requires the
additional `--allow-shared` flag. Check the reference and recipients before
approving. Import one source vault per explicit destination. Conflicts
default to renaming. Use `dern export --vault` with an exact reference to
limit the export to one vault.

### 5. Local Unlock Agent, SSH Agent, Passkeys, Devices & Machines

```sh
# Local unlock daemon (`dern-agent`); it serves only its local IPC socket
dern unlock --ttl 15m
dern agent start
dern agent status
dern lock

# OpenSSH SSH_AUTH_SOCK agent & Git SSHSIG (`ssh-mldsa44-ed25519`, `ssh-ed25519`, `ecdsa-sha2-nistp256`; RSA deferred)
dern ssh-agent start
dern ssh-agent list -L
dern ssh-agent git-config "Git Signing" --principal alice@example.com --apply
git show-ref && dern ssh-agent sign-commit --hash sha256 < payload.txt

# WebAuthn passkeys (`ML-DSA-44/65/87`, `ES256`, `EdDSA`) & FIDO CXF portability
dern passkey list --rp-id github.com
dern passkey get Personal github
dern passkey export-cxf --acknowledge-risk --out ./passkeys.cxf.json
dern passkey import-cxf Personal ./passkeys.cxf.json
dern passkey delete Personal github

# Device pairing, revocation & root rotation
dern device join --name laptop                  # displays QR/ticket for enrolled device
dern device add -                               # enrolled device reads ticket from stdin (--passkey for root cert)
dern device list
dern device revoke <id>                         # verify a recovery credential
dern device rotate-root --credentials 2

# Offline machines & signed CRLs
dern machine keygen --out machine.key
dern machine bundle api-prod --to dern-machine:... --ttl 1h --out bundle.json
dern machine crl --ttl 7d --out crl.json            # signed by the root: verify a recovery credential
dern machine run --key machine.key --bundle bundle.json --trust "$(dern anchor)" --crl crl.json -- ./server
# --crl is required (or --no-revocation-check); revocations it lists stay in the machine state
```

### 6. Enterprise Governance: Travel Mode, Audit Log, Shamir & Workloads

```sh
# Travel Mode: mark safe vaults, purge all excluded local state, restore on return
dern travel mark-safe TravelSafe
dern travel mark-unsafe Work
dern travel status
dern travel enable
dern travel disable

# Signed hash-chained team audit log & SIEM JSONL export
dern audit-log append Team itemAccessed --target item-1 --meta client=cli
dern audit-log verify Team
dern audit-log list Team --limit 20
dern audit-log export Team --out-file audit.jsonl
dern audit-log reset-head Team                  # accept the log after a reported deletion


# OIDC workload identity federation & Kubernetes External Secrets
dern workload verify-jwt --jwks jwks.json --issuer https://token.actions.githubusercontent.com --audience dern --token-file jwt.txt
dern workload issue-bundle --policy policy.json --jwks jwks.json --vault Prod --token-file jwt.txt --out-bundle bundle.json --out-machine-key machine.key
dern workload k8s-manifest --namespace prod --target-secret-name app-secrets --vault Prod --provider-url https://dern.internal/secrets --service-account app-sa -o eso.yaml
dern workload secret-provider --policy policy.json --jwks jwks.json --vault Prod --token-file jwt.txt
```

### Environment Variables

- `DERN_HOME`: override state directory (default `~/.dern`).
- `DERN_HANDLE`, `DERN_PDS`, `DERN_PLC`, `DERN_PASSWORD` (devnet only),
  `DERN_NO_BROWSER`: sign-in & identity resolution.
- `DERN_PASSPHRASE`, `DERN_NEW_PASSPHRASE`, `DERN_NO_AGENT`, `DERN_AGENT_SOCK`,
  `DERN_SSH_AUTH_SOCK`: keyring & daemon automation.
- `DERN_IMPORT_PASSWORD`, `DERN_BACKUP_PASSWORD`, `DERN_OIDC_TOKEN`:
  migration & workload token input.
- `DERN_MACHINE_KEY`, `DERN_BUNDLE`, `DERN_TRUST_ANCHOR`, `DERN_CRL`,
  `DERN_MACHINE_VAULT`, `DERN_MACHINE_STATE`: machine runner configuration.
- `DERN_NMH_ALLOWED_ORIGINS`: additional allowed Chrome/Firefox extension
  origins/IDs for `dern-nmh`. `dern-nmh` reaches the agent of `DERN_HOME`
  (else `~/.dern`), or `DERN_AGENT_SOCK`.

## Installing with Nix and Home Manager

`flake.nix` builds every desktop client:

| Package | What it is |
| --- | --- |
| `dern` (default) | The `dern` CLI with shell completions, and `dern-nmh` |
| `dern-desktop` | The Tauri desktop app (Linux and macOS) |
| `dern-gpui` | The GPUI desktop client, still a build spike (Linux) |
| `dern-browser-extension` | The browser extension: unpacked Chromium and Firefox bundles and an unsigned Firefox XPI |
| `dern-native-messaging-host` | `dern-nmh` with Firefox and Chromium host manifests for the extension above |

The Android, iOS and Flutter apps are not packaged.

`homeModules.default` (also `homeManagerModules.default`) adds
`programs.dern` to Home Manager:

```nix
{
  inputs.dern.url = "github:rawkode-academy/rawkode-academy?dir=projects/dern";

  # In your Home Manager configuration:
  imports = [ inputs.dern.homeModules.default ];
  programs.dern = {
    enable = true;                       # the CLI, and dern-agent as a user service
    agent.sshAgent.enable = true;        # SSH_AUTH_SOCK=~/.dern/ssh-agent.sock
    desktop.enable = true;               # the Tauri app
    browserExtension = {
      enable = true;                     # host manifests for Firefox, Chromium, Chrome and Brave
      chromium.loadUnpacked = true;      # load it into programs.chromium
      firefox.profiles = [ "default" ];  # install it into programs.firefox
    };
  };
}
```

`dern-agent` runs as a systemd user service on Linux and a launchd agent on
macOS, with `DERN_HOME` and any extra extension IDs it must accept. An agent
that `dern unlock` starts on demand drops every `DERN_*` variable, so it
accepts only the official Firefox and Chromium builds.

The extension is not in any store yet, so it installs unpacked. A public
manifest key pins the Chromium build's ID to
`lknjbncofofgcgdcdkaenhcpljimjhoa`, which `dern-nmh` allows by default, so it
stays paired across rebuilds. The key's private half was destroyed: the ID
only routes the browser to the host, and SAS pairing decides which extension
the agent trusts. Google Chrome ignores `--load-extension`; use "Load unpacked" on
`~/.local/share/dern/browser-extension/chrome`. The Firefox XPI is unsigned:
only Developer Edition, Nightly, ESR and unbranded builds load it, and only
with `browserExtension.firefox.allowUnsigned`, which lets that profile load any
unsigned add-on.

## Layout, Build & Test

`projects/dern` contains:

- `crates/*` — the 11 Rust workspace crates (MSRV 1.100, edition 2024,
  `unsafe_code = "forbid"`, except `dern-mobile` where `unsafe_code = "deny"`
  confines UniFFI scaffolding).
- `apps/desktop` — Tauri v2 desktop app (`src-tauri/` + Vite/React UI;
  see [apps/desktop/README.md](apps/desktop/README.md)).
- `apps/extension` — Manifest V3 Chromium/Firefox browser extension.
- `apps/android` — Gradle build whose `:platform` library holds the Android
  Kotlin every Android app shares: autofill, the credential provider, the
  Keystore, the clipboard, auto-lock, the OAuth keep-alive and recovery.
- `ios/` — iOS SwiftUI app, `DernKit`, and `DernCredentialProvider`.
- `lexicons/`, `specs/`, `fuzz/`, `devnet/`, `scripts/`, `flake.nix`,
  `env.cue`, `deny.toml`.

### Core Rust Workspace & Nix

Run `cuenv sync -A` from the monorepo root before workspace commands, or enter
the Nix shell (`nix develop`):

```sh
nix build .#dern                                # builds release CLI into ./result/bin/dern
nix flake check                                 # the packages and, on Linux, the Home Manager module
cargo fmt --all --check                         # or: cuenv task fmt
cargo clippy --workspace --all-targets -- -D warnings   # or: cuenv task clippy
cargo test --workspace                          # or: cuenv task test
cargo deny check advisories sources licenses    # or: cuenv task deny
```

### Releases

Pushing a `dern-v*` tag runs `.github/workflows/dern-release.yml`. It builds
the CLI with `nix build .#dern`, builds it again with `--rebuild` and fails
unless both match bit for bit, generates a CycloneDX SBOM from `Cargo.lock`,
attaches Sigstore build provenance and an SBOM attestation, and publishes a
draft GitHub release with the binary, its NAR hash and `SHA256SUMS`.

To check a release:

```sh
gh attestation verify dern-x86_64-linux --repo rawkode-academy/rawkode-academy
scripts/verify-release.sh dern-v0.1.0     # rebuilds from the tag with Nix and compares the NAR hash
```

The binary is linked against the Nix store, so it runs on a machine with Nix
(or after `nix copy`); other Linux users should build from source for now.

### Desktop (`apps/desktop`)

`apps/desktop/src-tauri` keeps its own isolated Cargo workspace:

```sh
(cd apps/desktop/src-tauri && cargo test && cargo clippy --all-targets -- -D warnings)
(cd apps/desktop && npm install && npm run build && npm test)
# Native desktop shell (requires WebKitGTK / WKWebView / WebView2):
(cd apps/desktop/src-tauri && cargo build --features tauri-desktop)
```

### Browser Extension (`apps/extension`)

```sh
(cd apps/extension && npm install && npm run check)  # typecheck, vitest run, builds dist/chrome & dist/firefox
```

### Shared Android Kotlin (`apps/android`)

The security-critical Android code lives in `apps/android/platform`.

```sh
scripts/android.sh [--release] [--abis arm64-v8a]   # dern-mobile for Android + Kotlin bindings into apps/android/platform
(cd apps/android && ./gradlew testDebugUnitTest lintDebug)   # JVM security tests and lint
cuenv task android                              # both, plus the signing-pin check
```

Without the generated bindings, `:platform` compiles its stub sources.

Google Play gets the native app. The `playRelease` workflow runs
`scripts/publish-play.sh` on every push to `main` that touches the app and
publishes to the internal testing track; a manual run picks the track and status. It builds `dern-mobile` with the release profile
for `arm64-v8a` and `armeabi-v7a` and runs `./gradlew :app:bundleRelease`. It
checks the bundle with `scripts/android-verify-bundle.sh`: every ABI has
`libdern_mobile.so`, every library uses 16 KB pages, the permissions and
backup and cleartext settings are right, the real bindings are compiled in,
and the bundle is signed by exactly the upload key, whose certificate it reads
from the upload keystore. Then `scripts/publish-play.mjs` uploads it. The
uploader refuses a `versionCode` that is not above the highest one Play has
seen. The `versionCode` is the workflow's run number plus 100, which continues
from the Flutter releases. With `mode: validate-only` (manual runs only), it
validates the Play edit and deletes it without committing.

```sh
scripts/android.sh --release --abis arm64-v8a,armeabi-v7a
(cd apps/android && ./gradlew -Pdern.buildNumber=<n> :app:bundleRelease)   # local release builds fall back to the debug key
DERN_KEYSTORE_PATH=<upload.jks> DERN_KEYSTORE_PASSWORD=<password> DERN_KEY_ALIAS=<alias> \
  scripts/android-verify-bundle.sh apps/android/app/build/outputs/bundle/release/app-release.aab
```

### Using the Android app

Select Dern as the autofill service. On a login field, tap **New login** or open **Choose from
Dern** and select **New login**. Enter a password or keep the generated one,
then tap **Save & fill**. Choose a distinct item name for each login.
On checkout forms, select a saved card or an identity for contact details.
For an unrecognised text field, use Android’s **Autofill** action and pick
the exact field to fill after choosing or creating an item.

When a login is saved for a website and an app asks for it, Dern warns you and
offers **Allow once** or **Always allow this app**. Always allowing adds that
app, by its name and signing certificate, to that login only. It syncs with the
login, so it also applies on your other devices and to the members of a shared
vault. The app is listed under **Websites and apps** on the login; remove it by
editing the login. Browsers can only be allowed once.

Dern knows the common Android browsers and fills by the website they show. To
use another one, open **Settings › Autofill › Trusted browsers**, tap **Trust
another browser** and choose the app. Only do this for a browser you would type
every password into yourself: a trusted app can claim to be any website and be
offered the login you saved there. Dern asks you to confirm it is you, ties the
choice to the app's signing certificate, and keeps it on that phone. It does not
sync, and it does not cover passkeys. Remove the app in the same place.

When you join a shared vault on Android, compare the owner's fingerprint or
choose **Compare a code instead**. Dern then exchanges a six-digit code with
the owner, who runs `dern contacts verify` naming your account; join only if
you both see the same code.

To bring passkeys in from 1Password or another password manager, open
**Settings > Passkeys > From another password manager** and send them from the
other app. Dern shows every passkey that arrived, grouped by the other app's
vaults when it names them. Choose a Dern vault for a whole group or for one
passkey, then save. Nothing is saved before that, and a passkey Dern already
has is skipped, so you can run it again. If Dern locks while the other app is
open, it keeps what arrived in memory for ten minutes. Sign in to a few sites
with the copies before you delete anything from the other app.

After a vault has synced once, Android can open its verified local copy and
save editor and autofill changes to the encrypted outbox without a connection.
A file added in the item editor is the exception: Dern attaches it once the item
is published, so without a connection the item is saved and the file is not. Dern
says so, and the file can be added from the item later.
The cloud icon counts changes still on this device. Tap it to retry, or open
**Settings → Devices & Sync** to inspect pending changes and conflicts. Keep the app installed
and its data intact until sync completes. Other devices and account recovery
cannot retrieve a change that has only been saved locally.

Dern retries while unlocked and resumes on unlock. Publication checks current
membership, key rotation and the original item version. Conflicting drafts
stay in the outbox. Shared links must be edited in the source vault. Saving an
edit is refused when the item has changed since you opened it, and so is a
name another item in the vault already has: neither replaces what is there.
Opening a new vault, changing membership and registering passkeys still require the
network.

On a phone with a screen lock, set-up protects the keyring with a Keystore
key unlocked by that screen lock, so there is no passphrase to choose. Pick
**Passphrase** on the set-up screen to use one instead; a phone without a
screen lock always asks for one.

Sync reuses unchanged writer revisions. For this account's changed repository
it requests paginated `com.atproto.space.listRepoOps` changes, including the
last verified commit as a continuity check. It falls back to listing records
when the checkpoint is missing, the head moves, or delta reads are unavailable.
Other writers' changed repositories still use full listings. Both paths verify
the resulting snapshot before saving its cursor.


### iOS (`ios/`)

```sh
scripts/ios.sh                                  # macOS: XCFramework + Swift bindings + Simulator build
scripts/ios.sh --test                           # macOS: also runs `xcodebuild test` on a simulator
scripts/ios.sh --bindings-only                  # Linux/macOS: regenerate ios/Generated/* UniFFI Swift bindings
```

### Formal Verification, Fuzzing & Devnet E2E

```sh
scripts/quint.sh 10000                          # Quint models (run mode, 10k traces/property; or: cuenv task quint)
scripts/quint.sh --verify 10000                 # simulation + Apalache bounded model checking (needs Java)
scripts/fuzz.sh 120                             # fuzz all 9 targets (parsers, pairing, bundle, view, items, cert, store, atproto, session)
cuenv task devnet                               # starts local PLC + 2 PDSes, runs devnet tests, e2e.sh, oauth-e2e.mjs
```

## Known Gaps

- **External cryptographic audit:** the protocol, CUE evaluation and client apps
  have undergone internal review, property testing, fuzzing and Quint formal
  modelling, not an external third-party cryptographic audit.
- **OAuth loopback sessions:** loopback OAuth grants expire after two weeks,
  requiring `dern login`; concurrent refreshes across separate CLI processes can
  invalidate a single-use refresh token.
- **Joining shared vaults & expiry sweeps:** a space only appears in
  `listSpaces` after joining or writing; grant expiry is enforced immediately by
  `view::build` for writes, while removing expired members and rotating the
  epoch key runs when an owner invokes `dern vault sweep`.
- **Metadata visibility:** PDS operators still see account DIDs, space
  membership lists, record counts, padded ciphertext sizes (up to 256 KiB) and
  write timestamps.

## Licence

Dern is licensed under the GNU Affero General Public License v3.0 or later.
See [LICENSE](LICENSE).
