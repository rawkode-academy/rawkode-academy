# Dern Security Design & Architecture Whitepaper

> **Status:** Prototype — not yet independently audited by an external cryptography firm. Do not rely on it for production high-value secrets until reviewed.

Dern (Scots for *secret* or *hidden*) is a post-quantum, end-to-end encrypted password and secrets manager built on a sans-IO hexagonal core (`dern-core`) with [atproto spaces](https://atproto.com/guides/spaces) as its identity, sharing, and synchronisation transport.

---

## 1. System Architecture & Threat Model

### 1.1 Architectural Boundaries

```text
          ┌──────────────── dern (CLI) / desktop / extension / android / ios ─────────────────┐
          │      clap CLI · Tauri v2 · MV3 + dern-nmh · Kotlin Compose · SwiftUI/DernKit      │
          └──────┬──────────────────────┬───────────────────────┬───────────────────────┬───────┘
                 │                      │                       │                       │
     ┌───────────▼──────────┐ ┌─────────▼──────────┐ ┌──────────▼─────────┐ ┌───────────▼──────────┐
     │     dern-atproto     │ │     dern-store     │ │    dern-pairing    │ │      dern-agent      │
     │ Directory, Publisher,│ │ Keyring v3,        │ │ MailboxChannel,    │ │ IPC daemon, SSH/Git, │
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

`dern-core` performs zero network, disk, or clock I/O. Every external dependency sits behind explicit traits in `dern_core::ports` (`Directory`, `Publisher`, `VaultTransport`, `PairingMailbox`, narrow `TrustStore` sub-traits `PinStore` / `RollbackStore` / `VaultCacheStore` / `OutboxStore` / `RotationStore` / `GeneratorHistoryStore` / `TravelStore` composed by `TrustStore`, `Evaluator`, `Clock`, `Signer`, `Opener`), while `crates/dern-core/src/engine/` is factored into focused sub-modules (`mod.rs`, `account.rs`, `sync.rs`, `items.rs`, `passkeys.rs`, `enterprise.rs`, `tests.rs`), allowing deterministic unit, property, and adversarial scenario testing without network dependencies.

### 1.2 Adversary Model & Trust Assumptions

Dern operates under a **zero-trust storage & transport model**:

| Component | Trust Level | Assumed Capabilities / Threats |
| --- | --- | --- |
| **PDS & atproto transport** | **Untrusted** | Reads all stored ciphertext and metadata; modifies, reorders, duplicates, backdates, or withholds any record (`RootRecord`, `RootRotationRecord`, `DeviceRecord`, `RevocationRecord`, `RecoverySet`, `MetaRecord`, `EnvelopeRecord`, `ItemRecord`, `BlobRecord`, `InviteRecord`, `AuditEntry`, `RecoveryShareRecord`, `PairingMessage`); serves stale snapshots or removed members' repos ("leaky host"); breaks TLS/ES256/P-256 classical auth (including post-quantum "harvest now, decrypt later"). |
| **Pairing network / ticket carrier** | **Untrusted** | Observes, drops, replays, reorders, or injects pairing mailbox messages; may observe a leaked pairing QR/ticket out of band. |
| **Browser page / WebView DOM** | **Untrusted** | Executes arbitrary page JavaScript; inspects regular DOM nodes; calls `navigator.credentials.create/get`; may attempt synthetic clickjacking, origin spoofing, or reading extension storage. |
| **Vault non-owner writers** | **Constrained** | Hold valid device keys and current vault epoch keys; may write malformed item types, attempt CUE/env injection, collide on owner item names, write after grant expiry, or race concurrent rotations. |
| **Vault co-owners** | **Constrained** | May wrap keys for members during valid epochs, but only the vault **authority** (the DID in `VaultRef`) may sign `MembershipLog` mutations. |
| **Local disk / storage engine / backups** | **Untrusted at rest** | Subject to offline filesystem inspection, SQLite/Turso page and column inspection, device seizures while locked or in Travel Mode, and backup leaks. |
| **Client endpoint (while unlocked)** | **Trusted TCB** | The local OS process, memory, and local clock (`SystemClock`) while the user has unlocked the keyring are trusted. Hardened via `unsafe_code = "forbid"` (except UniFFI scaffolding in `dern-mobile`), `Zeroize` / `ZeroizeOnDrop`, `PR_SET_DUMPABLE=0`, `RLIMIT_CORE=0`, strict file permissions (`0700`/`0600`), and hardware key wrapping on mobile and desktop. |

---

## 2. Cryptographic Primitives, Key Hierarchy & Domain Separation

### 2.1 Primitives

Dern uses **no classical signatures** anywhere in its own protocol and **only hybrid post-quantum key encapsulation**:

| Role | Primitive & Parameters | Details |
| --- | --- | --- |
| **Digital signatures** | **ML-DSA-65** (FIPS 204) | Context string `b"dern/v1"`. Production code signs exclusively via `&dyn Signer` (`Signer::sign`), which invokes FIPS 204 **hedged/randomised signing** (`sign_randomized` with OS CSPRNG) for fault-injection resilience. `MlDsaKey::sign_deterministic` is used solely for known-answer tests (`tests/kat.rs`). |
| **Key encapsulation (KEM)** | **X-Wing** (`ML-KEM-768` + X25519, IETF draft-06) | Hybrid security: remains IND-CCA2 secure if either ML-KEM-768 or X25519 holds. Single-use DEM keys derive via `HKDF-SHA256` (`dern/v1/kem-dem` + `info` with `ChaCha20-Poly1305` and zero 96-bit nonce, or `dern/v2/kem-xchacha-dem` + `info` with `XChaCha20-Poly1305` and random 192-bit nonce). |
| **Symmetric AEAD** | **XChaCha20-Poly1305** | 256-bit keys and fresh random 192-bit OS-CSPRNG nonces per encryption; preserves 128-bit security margin against Grover's algorithm and eliminates nonce collision risk across devices. |
| **KDF / Subkey derivation** | **HKDF-SHA256** & **Argon2id** | Domain-separated key derivation (`dern/v1/*`, `dern/v2/*`, `dern/v3/*`). Password stretching uses Argon2id (`64 MiB`, `t=3`, `p=1` default; enforced untrusted bounds `16 MiB..=1 GiB`, `t=1..=100`, `p=1..=16`, salt `16..=64` bytes). |
| **Local database encryption** | **Turso AEGIS-256** + **XChaCha20-Poly1305 column AEAD** | Dual-layer encryption at rest across storage engine and schema v4 application columns (Section 4.4). |

### 2.2 Canonical Transcripts & Domain Separation

Dern **never** hashes, signs, or authenticates raw JSON strings. A PDS can reorder JSON keys or re-encode whitespace; therefore every signature and AEAD associated-data tag is computed over a `dern_core::encoding::Transcript`:

- Every `Transcript` starts with `("domain", <domain_string>)` and appends `(label, value)` pairs with big-endian `u32` length prefixes (`u32::to_be_bytes(len) || bytes`).
- Optional fields use `append_opt` (`tag = 0` for absent, `tag = 1 || len || value` for present), preventing ambiguity between absent and empty values.
- Domain separators across the protocol:
  - **Identity, recovery & rotation:** `dern/v1/root`, `dern/v1/device`, `dern/v1/device-vouched`, `dern/v1/revocation`, `dern/v1/account`, `dern/v1/account/root+kem`, `dern/v2/root-rotation`, `dern/v2/pwhash`, `dern/v2/muk`, `dern/v2/recovery`, `dern/v2/recovery-aad`
  - **Vaults, envelopes, items & blobs:** `dern/v1/kem-dem`, `dern/v2/kem-xchacha-dem`, `dern/v1/meta-name`, `dern/v1/meta`, `dern/v2/envelope-rkey`, `dern/v1/envelope-context`, `dern/v1/envelope`, `dern/v1/item-key`, `dern/v1/item`, `dern/v1/item-aad`, `dern/v2/blob`, `dern/v2/blob-chunk-aad`, `dern/v2/invite`, `dern/v2/invite-name`, `dern/v2/invite-rkey`
  - **Pairing & Native Messaging:** `dern/v2/pairing-ticket`, `dern/v1/pairing-session`, `dern/v1/pairing-aead`, `dern/v1/pairing-aad`, `dern/v1/pairing-sas`, `dern/v1/pair-hello`, `dern/v1/pair-commit`, `dern/v1/pair-root`, `dern/v1/pair-challenge`, `dern/v1/pair-code`, `dern/v1/pair-welcome`, `dern/v1/pair-ack`, `dern/v1/nmh-handshake`, `dern/v2/nmh-handshake-aad`, `dern/v2/nmh-client-nonce-commitment`, `dern/v2/nmh-handshake-transcript`, `dern/v2/nmh-sas`, `dern/v2/nmh-c2s`, `dern/v2/nmh-s2c`, `dern/v1/nmh-frame`
  - **Machines, audit log, Shamir, backups & local storage:** `dern/v1/bundle-context`, `dern/v1/bundle`, `dern/v2/crl-root`, `dern/v2/crl-device`, `dern/v2/audit`, `dern/v2/shamir-commit`, `dern/v2/shamir-share`, `dern/v2/recovery-share`, `dern/v2/recovery-share-aad`, `dern/v2/recovery-share-sig`, `dern/v2/recovery-share-rkey`, `dern/v1/backup-aead`, `dern/watchtower/v1/reuse-hmac`, `dern/watchtower/v1/password-reuse`, `dern/v1/keyring`, `dern/v2/keyring`, `dern/v3/protector`, `dern/v3/protector/dpapi`, `dern/v3/fido2-hmac-kek`, `dern/v3/fido2-wrap`, `dern/v3/fido2-data`, `dern/v2/turso-col`, `dern/v2/turso-col-aad`, `dern/v2/known-vault-tag`

### 2.3 Key Hierarchy

```mermaid
flowchart TD
    UV["Verified passkey or security key"] --> PRF["Local PRF result"]
    PRF --> REC["Per-credential envelope in a root-signed set"]
    REC --> ACCT["AccountKeys (ML-DSA-65 RootKey + X-Wing AccountKey)"]

    ACCT -->|RootKey signs| D1["DeviceKeys (Full / Machine: ML-DSA-65 + X-Wing)"]
    D1 -->|Full device vouches| D2["DeviceKeys (Vouched Full / Machine)"]
    ACCT -->|AccountKey receives| ENV_A["Account VaultKey Envelopes"]
    D1 -->|Device KEM receives| ENV_D["Device VaultKey Envelopes"]
    ENV_A --> VK["VaultKey (256-bit symmetric)"]
    ENV_D --> VK
    VK -->|XChaCha20-Poly1305| ITEM["ItemPlaintext (padded 256B..256KiB) + Vault Name + BlobKey"]
```

**Enrolled devices never store `AccountKeys`** (`RootKey` or `AccountKey` private halves). A compromised laptop can write to vaults it holds envelopes for and vouch for new devices, **but cannot revoke devices, mint root rotations, or recover other devices' vaults without account key access**.

---

## 3. Credential replacement and root rotation

See [passkey recovery](passkey-recovery.md) for enrolment and platform requirements.
Each credential opens a separate authenticated envelope for the same account seeds.
The personal vault contains a signed set indexed by the digest of the signing root.
Adding a passkey keeps the existing envelopes byte for byte and appends one.
After verifying a current credential and the new one, the client signs the
complete ordered set and uses `space.createRecord` with key
`<root digest>.<slot count>`. A concurrent addition at the same count must
fail on an honest host. The client verifies the exact published revision.
Readers require the unsuffixed initial record and each consecutive signed
extension. Devices remember an encrypted digest of the latest observed set
per root and reject shorter sets and divergent branches. A fresh device
without that history cannot detect a withheld final addition. Older clients
see the initial set only. Updates across roots and vaults remain non-atomic.

Testing a credential verifies its assertion and opens its own envelope.
A selective replacement or removal requires a fresh proof from every retained
credential. Each retained credential protects newly generated account keys
after rotation. Replacing the sole credential requires proving it and enrolling
a verified successor. Removing the sole credential is forbidden.

After a root rotation the device wraps every vault key it holds, of past
epochs too, to the new account key, rotates the vaults the account owns, and
deletes the account's own envelopes for the old account key. An envelope for
an epoch whose key the device does not hold stays, because nothing replaces
it. In a vault another account owns, the owner's envelope for the old key
opens the current epoch until the owner rotates. A member who can write leaves
an envelope of their own there, which tells the owner: the vault warns, stays
usable, and `dern vault sweep --auto` rotates it. A member who can only read
cannot leave one, so Dern asks that member to tell the owner.

On an enrolled device, `Engine::replace_passkeys` requires a fresh proof from
the current set and at least one verified replacement. It rejects travel mode
and requires authority over every known vault. It stages and verifies the
new set before switching signing and account encryption keys, certifying
active devices and rotating owned vault epochs. Revoke a lost device separately.

A pinned client checks the signed root transition. A fresh CLI installation
can compare the current DID and fingerprint with an independent copy using
`dern recover --expected-anchor`. Update that copy after rotation. Old
credentials may still decrypt retained history. Publication across vaults
is non-atomic and a malicious PDS can withhold updates or present a fork.
Do not treat replacement as complete after a partial failure.

---

## 4. Cryptography, Storage Hardening & In-Memory CUE Evaluation

### 4.1 Trust Anchors, Certificates & Revocation

- **No silent third-party TOFU:** Every account's root key is identified by `<did>#<sha256_hex(root_key)>` (`TrustAnchor`). Sharing or opening a shared vault refuses unconfirmed authorities unless verified out of band (`dern contacts verify`, `dern anchor`, `confirm_account`, `join --trust`). There is no DNS anchor. Confirmed contacts sync encrypted via `.dern/contacts` and `.dern/index`.
- **Private identity spaces (`identity::check`, `PinStore::commit_identity`):** Root, rotation, device and revocation records live in the account's own member space (`academy.rawkode.dern.identity`, key `self`), never in the public repo. Read grants go only to accounts that confirmed each other or share a vault (`share_identity_with`, additive; `reconcile_identity_readers` sets them exactly, and only after a complete fresh read of every source). Record keys are content-addressed and create-only. Each change writes an `identityHead` (create-only, `h<seq>`) signed by a full device that counts in the result, listing the digest of every standing record and the previous head's digest. `check` is pure: the heads must form one chain from the marker to the newest with no gap, fork or replaced marker head; every listed record must be served; the listed records verify with `VerifiedAccount::verify` against the pin and remembered revocations; and a valid revocation no head lists yet is applied anyway. `commit_identity` then moves the pin by compare-and-swap, extends remembered revocations, and stores the marker and cache in one transaction. Markers are kept only for pinned accounts, so a host serving a forged identity on first contact cannot leave a marker that later refuses the genuine one. A space the reader may not read is indistinguishable from a missing one and fails closed. `specs/identity.qnt` models withheld, rolled-back and forged heads.
- **First-valid-wins certificate chains (`cert::reachable`):** Processes `DeviceRecord`s in list order; the first valid certificate for each `device_id` anchored to the root or an already-admitted `DeviceKind::Full` device wins. `verify_chain` verifies that `(public, name, kind)` matches the leaf.
- **Cascading revocation & withholding resistance:** Revoking a device transitively revokes every device it vouched for regardless of timestamps. Observed revocations are persisted in `TrustStore::remember_revocations` so a PDS omitting `RevocationRecord`s later cannot restore a revoked device. Offline machine verification accepts `SignedCrl` snapshots (`academy.rawkode.dern.crl`). `dern machine run` requires one unless `--no-revocation-check` is given. Only the account root key signs CRLs (`dern machine crl` verifies a recovery credential first); `verify_crl` refuses a device-signed one, because a revoked or stolen device could otherwise vouch for itself with a fresh, empty CRL, or revoke every other device and the machine. So a revoked device can at most withhold the newest CRL until the last one it holds expires (at most `MAX_TTL`), after which the machine stops running. The machine's `ReplayGuard` keeps the newest CRL issue time (capped at its own clock) and every revoked device it has seen, so it refuses older CRLs and bundles from revoked devices on later runs; a CRL that revokes the issuer of the newest applied bundle clears the epoch that bundle set. The bundle epoch is the issuer's word, so the guard rations it: it may advance at most `MAX_EPOCH_ADVANCE` epochs in all, recovering one per `EPOCH_ADVANCE_PERIOD` (a day), so a chain of bundles cannot ratchet it further than one bundle could. The floor a bundle sets binds only while that bundle could still be live: a bundle issued more than `MAX_TTL` after the newest applied one is not held to it, so an inflated epoch (including on the first bundle a machine applies) locks legitimate bundles out for at most `MAX_TTL`, and older bundles stay refused. A burst of more rotations than the allowance between two bundles is refused until the allowance recovers or the floor lapses; deleting the machine state clears it at once.

### 4.2 Vault Confidentiality, Membership Log & Crash-Resumable Rotation

- **Authority-only `MembershipLog`:** Only the vault authority's devices may sign `MetaRecord` entries (`seq = 0, 1, ...`, `rkey = s<seq>`) in the authority's own repo with strictly sorted member DIDs. Entries are written create-only: when two of the authority's devices write the same `seq` at once, the second gets a conflict error and must start again from the new head, so a device with an older view never replaces an entry others have accepted. Only an entry the verified log rejects (for example one signed by a revoked device) is deleted to free its key. Deterministic fork resolution prefers the device's `meta_high_water` (`seen`) branch, then an active-device-anchored branch of greatest depth, then highest SHA-256 digest.
- **4-step crash-resumable `Rotation`:**
  ```text
  Planned ─▶ RevokingAccess ─▶ WrappingKeys ─▶ Reencrypting ─▶ Activating ─▶ Done
  ```
  `Engine::drive_rotation` persists each `Rotation` state (including `new_key: VaultKey`) encrypted into `TrustStore::save_rotation` before executing its effect. On crash recovery (`resume_rotation` / `rotate` / `unshare` / `sweep`), the persisted plan resumes cleanly. Right before `Activating`, `execute_rotation_step` re-syncs the vault (`open_vault`) and re-encrypts any concurrent old-epoch delta writes (`reencrypt_delta_items`) into `new_epoch` at a strictly higher version. The plan records the digest of the membership entry it was made from (`Plan::base`). If another device's entry follows that one, the rotation ends with a conflict error and its plan is cleared, so a removal that lost the race is never reported as done. Envelope keys name the author's device, so two devices rotating at once keep separate envelopes. While another device's rotation is part-way, edits are refused with advice to run `dern vault rotate`, which finishes with a rotation of its own and steps over the item versions the other one left.
- **Items, blobs & rollback protection:** `ItemRecord`s bind `(vault, item_id, epoch, version, prev, created_at, AuthorRef)` in `dern/v1/item-aad`, pad plaintexts to 7 buckets (`256 B`, `1 KiB`, `4 KiB`, `16 KiB`, `64 KiB`, `128 KiB`, `256 KiB`), enforce `created_at` and `ViewContext::now` against grant `expires_at`, resolve same-name collisions in favour of owner-authored items, and pin monotonic `(version, epoch, digest)` marks in `TrustStore`. File attachments (`academy.rawkode.dern.blob`, up to `32 MiB`) stream into fixed `64 KiB` padded chunks (`65,536` bytes: `4`-byte length prefix + payload + zero pad), each encrypted with `XChaCha20-Poly1305` under a fresh `blob_key` binding `(vault, item_id, blob_id, chunk_index, is_final)` in `dern/v2/blob-chunk-aad` and verified against the ciphertext SHA-256 stored inside `ItemPlaintext`.

### 4.3 Keyring (`dern-store::keyring`) & OS Protectors (`dern-agent::protectors`)

- **Atomic `fd-lock` keyring:** `keyring.json` (v3 multi-account `AccountProfile`s) is exclusively locked via `fd-lock`, written to a `0600` temp file and `fsync`ed before atomic rename, and opened with `O_NOFOLLOW` on Unix to refuse symlinks.
- **Keyring sealing:** Sealed with `PassphraseProtector` (`Argon2id` + `XChaCha20-Poly1305`, binding format version, scheme, and Argon2id parameters in `Transcript("dern/v2/keyring")`) or `DeviceKeyProtector` (hardware/Keystore/Secure Enclave 256-bit key).
- **Desktop/CLI OS protectors (`dern-agent::protectors`):** Pure-Rust subprocess adapters (`SystemCommandRunner` with `DERN_*` scrubbed from child environments and secrets passed via stdin, zero C-library dependencies) implement:
  - `MacOsKeychainProtector` (`security`)
  - `LinuxSecretServiceProtector` (`secret-tool`)
  - `WindowsDpapiProtector` (DPAPI `ProtectedData` via PowerShell)
  - `Fido2HmacSecretProtector` (`fido2-assert` `hmac-secret` extension, binding `dern/v3/fido2-hmac-kek` and `dern/v3/fido2-wrap`)

### 4.4 Turso Defence-in-Depth (`dern-store::trust`, Schema v4)

`TursoTrustStore` combines two independent cryptographic layers across `0700` state directories and `0600` DB/WAL/SHM/journal files:

1. **Storage engine layer:** Turso native **AEGIS-256** database encryption under `db_key`.
2. **Application-layer column AEAD (schema v4):** A dedicated column subkey `col_key = HKDF-SHA256(db_key, "dern/v2/turso-col")` seals sensitive blobs with `XChaCha20-Poly1305` across all 14 tables (`pins`, `item_marks`, `meta_heads`, `revocations`, `snapshots`, `known_vaults`, `accounts`, `rotation_plans`, `item_index`, `write_outbox`, `sync_cursors`, `generator_history`, `travel_state`, and `audit_heads`).
   - Every cell binds `(table, row_key, schema_version)` via `Transcript("dern/v2/turso-col-aad")`, detecting cross-table moves, row swaps, bitflips, and version downgrades.
   - `item_marks` and `meta_heads` cross-check SQL integer columns against authenticated packed blobs.
   - `known_vaults` keys rows by a secret keyed tag (`Transcript("dern/v2/known-vault-tag")`), hiding vault URIs even at SQL-column granularity.
   - Legacy v1/v2/v3 databases upgrade atomically inside a single `Immediate` transaction before updating `PRAGMA user_version = 4`.

### 4.5 In-Memory Offline CUE Evaluation (`dern-cue` on rscue)

CUE is evaluated in process by [rscue](https://github.com/rawkode/rscue), a pure-Rust CUE evaluator, pinned in `Cargo.toml` to an exact git commit (`deny.toml` allows only that repository as a git source). rscue contains no `unsafe` code at the pinned commit. `crates/dern-cue/src/backend.rs` is the only code that talks to it. rscue's loader always links its OCI registry client (`ureq` with rustls' `aws-lc-rs` provider), so `aws-lc-sys` is compiled into every build even though dern never constructs that client; dern's own TLS keeps selecting the `ring` provider explicitly.

- **Pure in-memory overlay:** vault modules and the generated `zz_dern_items.cue` are mounted at a virtual root (`/__dern_inmem_overlay__`) in `OverlayFs`, a read-only `rscue_core::FileSystem` implemented in `dern-cue` whose file contents are `Zeroizing` buffers, wiped when evaluation ends. rscue's loader is opened with `CuePackageLoader::with_offline_fs`, so every read goes to `OverlayFs`: paths outside it do not exist, whatever is on disk (`never_reads_the_disk_under_the_overlay_root` mounts the overlay over a real directory and proves its files are never seen). The module cache root is pointed inside the overlay, so `$CUE_CACHE_DIR`/`$XDG_CACHE_HOME`/`$HOME` are never consulted, and `@tag(var=...)` injection (the only path that reads the process environment or working directory) stays off. Zero plaintext secrets or module files touch disk, `/tmp`, `/dev/shm`, or CUE caches.
- **Offline, always:** the offline loader uses rscue's `OfflineRegistryClient`, which refuses every registry request, so rscue's OCI client, `CUE_REGISTRY` parsing and Docker credential lookup (the only code in rscue that reads the OS file system or opens sockets) are never reached. `cue.mod/module.cue` is parsed before evaluation and any `deps` entry is refused (`Registry` error), whatever `allow_registry` says. The Go bridge's opt-in, `cue.mod/sum.cue`-pinned registry fetching is not offered: rscue's loader has no hook to verify fetched modules against pins (see the gaps below). `allow_registry: true` still requires `cue.mod/sum.cue` to be present, as before, but cannot enable fetches.
- **Overlay validation:** every path must be relative, made of named components (no empty, `.` or `..` components, no `\`, `:` or NUL), and unique case-insensitively; `cue.mod/module.cue` must exist and declare a language version. These mirror the Go bridge's `validateOverlayRelPath` and `modfile.Parse`.
- **Resource budgets:** rscue has no cancellation or output limits, so `backend.rs` adds them: module sources nesting brackets or string interpolations more than `256` levels deep are refused before parsing (rscue's recursive parser otherwise overflows its stack on a few thousand nested lists, which aborts the process); evaluation runs on its own thread (32 MiB stack) and the caller stops waiting after the timeout (`10s` default, `60s` max); export streams into `BudgetWriter`, which refuses to grow past the output budget (`16 MiB` default, `64 MiB` max); the exported JSON is then checked for nesting depth (`64`) and node count (`250,000`).
- **Semantics kept from the Go bridge:** only the `vault` package is loaded (`.:vault`); hard errors (conflicts, failed constraints) anywhere outside optional fields, and required (`!`) data fields never given, fail evaluation; incomplete values export as `null` (rscue's lenient JSON export), which `dern-cue` then reports per item as "required but missing or incomplete"; integral floats export as integers, as Go's `float64` decoding did. `src/golden_tests.rs` replays 157 inputs (every built-in type, valid and invalid, module shapes and awkward values) against outputs captured from the Go bridge before it was removed; the four inputs where rscue knowingly differs are annotated in `tests/fixtures/bridge_golden.json`.
- **Copies of secrets dern cannot wipe:** item values reach rscue as CUE source text, and rscue copies them into structures it owns and frees without zeroizing: the `Vec<u8>` returned by each `FileSystem::read_bytes` and the `String` decoded from it, the loader's source map (`InMemorySourceMap`), parser tokens and AST string literals, interned labels, evaluated string values (`EvalNode`), and strings computed by builtins. `dern-cue` wipes what it owns: the generated items source, the overlay's file buffers, and every buffer the exported JSON passes through. The parsed `serde_json::Value` result is returned to the caller unwrapped, as before. rscue also keeps a process-wide regular-expression cache keyed by pattern text: patterns written in a schema are not secret, but a pattern computed from an item value (`=~ items.x.value`) would stay in memory for the life of the process. On timeout the evaluation thread cannot be stopped: it runs to completion, holding its copies, and then frees them. A panic inside rscue is reported as an internal error without its message, but Rust's default panic hook still prints that message to stderr.
- **Injection & error isolation:** `items_source` passes item names and values exclusively through `cue_string` (ASCII-escaped literals; `\(` is escaped as data), `redact_secrets` scrubs concrete field values (quoted, unquoted, trimmed, and multiline segments) from CUE error messages, and `Evaluator::evaluate_isolated` quarantines malformed non-owner writer items with warnings rather than breaking vault reads.

---

## 5. Desktop (`apps/desktop`), Local Agent (`dern-agent`) & Extension (`apps/extension`)

### 5.1 Desktop App (`apps/desktop`)

- **Strict WebView CSP:** Configured identically in `src-tauri/tauri.conf.json` and `index.html`:
  `default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'` (`withGlobalTauri: false`). The WebView cannot make network requests directly.
- **Zero-secret WebView IPC:** All cryptography, `Engine`, keyring, and PDS networking live strictly inside Rust (`src-tauri/src/backend.rs`). Raw `VaultKey`, `DeviceKeys`, `AccountKeys`, account PRF results, and passkey `privateKey`s never cross Tauri IPC. Item listings and Inspector responses carry masked placeholders (`secret: true`) until an explicit single-field reveal, and copy actions route directly through `dern_agent::ConcealedClipboard` (30-second auto-clear + immediate lock wipe).

### 5.2 Local Unlock Daemon (`dern-agent`) & Native Messaging (`dern-nmh`)

- **Authenticated local IPC:** `AgentServer` listens on a `0600` Unix domain socket (inside a `0700` dir under `fd-lock`) or Windows Named Pipe, enforcing same-UID peer credentials (`PeerPolicy`).
- **Auto-lock, shared TOTP & memory hygiene:** Tracks both monotonic (`Instant`) and wall-clock (`SystemTime`) sources to detect suspend/sleep jumps, listens for OS sleep/screen-lock signals (`logind`/macOS/Windows), locks on idle TTL (`15m` default), and zeroises all unlocked keys and caches immediately on lock. A lock that arrives while an unlock is in flight wins: the new keys are zeroised, not installed. After five unlock attempts rejected for wrong credentials, each further attempt waits a pause that starts at one second and doubles up to five minutes. Attempts are counted separately for local IPC and for each Native Messaging origin, so a paired extension that guesses cannot lock out the CLI or desktop app, and failures that are not wrong credentials (a network or PDS error, a missing keyring) do not count. A machine that sleeps for longer than the idle TTL while an unlock is in flight stays locked. TOTP generation across `dern-core`, `dern-cli`, `dern-agent`, `dern-import`, `dern-mobile`, and Desktop shares `dern_core::totp` (`totp-rs` inside `Zeroizing` buffers). Privileged actions (such as SSH signing or NMH pairing) route through explicit `ApprovalHandler` checks.
- **E2E-encrypted Native Messaging (`dern-nmh`):** Communicates over Chrome/Firefox 4-byte little-endian frames (`<= 1 MiB`), validates the caller against `ExtensionAllowlist` (`dern@rawkode.academy`, the Chromium build's `chrome-extension://lknjbncofofgcgdcdkaenhcpljimjhoa/`, or `DERN_NMH_ALLOWED_ORIGINS`, rejecting wildcards; the Chromium ID comes from a public manifest key whose private half was destroyed, so any unpacked extension can claim it and the allowlist only routes, while the SAS pairing below admits), performs an ephemeral **X-Wing** key exchange and derives the channel keys and SAS code from the session secret, the client nonce and a hash of the whole handshake transcript (`dern/v2/nmh-handshake-transcript`: version, origin, nonce commitment, the extension's X-Wing public key, session ID, server nonce, KEM encapsulation and ciphertext, pairing flag). A relay in the middle that swaps the X-Wing key therefore leaves the two sides with different transcripts, keys and codes. The extension commits to its nonce in `Hello` and reveals it only after `ServerHello`, so both transcripts are fixed before the value that decides the codes is known, and the relay cannot search for codes that match (it succeeds by chance one time in a million), requires user confirmation of a matching **6-digit SAS code** (`MAX_SAS_FAILURES = 5`, failing closed with `AgentError::PairingRequired` otherwise; the desktop app never shows its own copy, it asks for the code the browser shows and refuses an approval without it), and encrypts all subsequent `AgentRequest` / `AgentResponse` frames with `XChaCha20-Poly1305` under directional keys (`dern/v2/nmh-c2s` / `dern/v2/nmh-s2c`) and monotonic sequence numbers in AAD. Pairing confirmation (`PairingCode`) and `ApproveAction` are refused over Native Messaging and answer only direct local IPC. Unpaired sessions expire after five minutes (an expired session can no longer reveal its nonce or send requests), each origin keeps at most four unpaired sessions (the oldest goes first, so two browser profiles of one extension can pair at once), and the agent keeps at most 32 sessions, dropping unpaired ones first. NMH protocol version 2 (the nonce commitment and transcript binding) is not compatible with version 1, so dern-agent and the browser extension must be released and updated together; each side reports a version mismatch with that advice. Handshakes are not rate limited: the transcript binding already gives a relay nothing to gain from extra handshakes, and a shared limit would let any caller keep the real extension from connecting.
- **No TCP listener:** `dern-agent` opens no TCP socket. Clients reach it only through the authenticated local IPC socket above, the `OpenSSH` `SSH_AUTH_SOCK` socket (same `0600`/same-UID rules) and `dern-nmh`, which the browser starts as a child process and talks to over standard input and output. The loopback HTTP bridge that once served a Flutter web client has been removed together with that client, so no browser page can reach the agent over `127.0.0.1`. The only loopback TCP listeners in Dern are the short-lived OAuth redirect listeners in `dern-atproto`.

### 5.3 Manifest V3 Browser Extension (`apps/extension`)

- **No code on pages by default:** The default install holds `activeTab`, `scripting`, `nativeMessaging`, `alarms` and `storage`, and no host permission, so the install prompt has no all-sites warning and no Dern script runs on any page. A fill from the popup injects `contentMain.js` into that tab's top frame only, under `activeTab` (`siteAccess.ts`). Inline autofill, save prompts and passkey interception need Dern on every page first, so they are an opt-in in Settings: granting the optional `https://*/*` host permission registers the isolated content script and the `MAIN`-world `pageWebAuthn.js` with `scripting.registerContentScripts`, and removing it unregisters them. `fillConfirm.html` stays the only web-accessible resource, served at a per-session URL in Chromium (`use_dynamic_url`); a confirmation is still bound to its tab and token and counts only when the top frame reports it presented.
- **Zero secrets in browser storage:** `NonSecretPrefsStore` stores only non-secret UI preferences and non-secret pairing status in `chrome.storage.local`, actively rejecting any object containing secret-like keys (`password`, `passphrase`, `secret`, `privateKey`, `vaultKey`, `deviceKey`, `c2s`, `s2c`, `sasCode`, `kemKey`, `decrypted`, etc.). Pending login captures live only in service-worker memory with a 60-second TTL and clear immediately on lock, tab close, or navigation.
- **Strict extension CSP:** Manifest enforces `script-src 'self'; style-src 'self'; object-src 'none'; base-uri 'none'; form-action 'none'` (verified by `scripts/build.mjs`).
- **Closed Shadow DOM & trusted-event autofill:** Inline UI and dropdowns render inside a `ShadowRoot` with `mode: "closed"` (`ClosedShadowUi`), require `event.isTrusted === true` on user gestures, and validate frame origins strictly (`psl` + IDN homograph checks).
- **WebAuthn Level 3 interception (opt-in):** `pageWebAuthn.ts` (`MAIN` world at `document_start`, registered only while the all-sites permission is granted) captures native `navigator.credentials.create` and `get` before page scripts run and bridges `publicKey` requests to `IsolatedWebAuthnBridge` -> service worker -> `dern-nmh` -> `dern-agent`, validating RP ID / origin against the Public Suffix List and delegating transparently to the browser's native authenticator on fallback.

---

## 6. Mobile Clients (`apps/android/` & `ios/`)

The native Android and iOS apps bind `crates/dern-mobile` (`DernClient`) via `UniFFI` and evaluate CUE schemas purely in memory through `dern-cue` (rscue, compiled into `dern-mobile`; no separate native library).

Every native client must keep the protections catalogued in [`client-conformance.md`](client-conformance.md) (S1-S28), which names the layer that enforces each one, its tests and each client's evidence. Removing or weakening a row there needs a change to this document in the same pull request. The shared policy behind them lives in `crates/dern-session` (§6.4).

### 6.1 Android (`android/`)

- **Hardware-gated keyring:** Random 32-byte wrapping key sealed with an AES-256-GCM key in the Android Keystore (StrongBox when available), configured with `setUserAuthenticationRequired(true)`, `setUnlockedDeviceRequired(true)`, fresh per-use authentication (`setUserAuthenticationParameters(0, ...)`), and staged alias rotation (`StagedDeviceKey`) so old aliases are deleted only after keyring persistence succeeds.
- **Screen, overlay & clipboard protections:** `MainActivity`, `CredentialCreateActivity`, and `CredentialGetActivity` set `FLAG_SECURE` (blocking screenshots/recordings), `setHideOverlayWindows(true)` (API 31+), `filterTouchesWhenObscured = true`, and `IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS`. `DernApplication` locks after 5 minutes in the background and on screen-off (`AlarmManager` / `elapsedRealtime()`). `ClipboardHelper` tags copied secrets `EXTRA_IS_SENSITIVE` and clears after 60 seconds or on lock.
- **Autofill & browser/app pinning:** `DernAutofillService` offers Android 11+ inline keyboard suggestions and enforces strict URL matching (HTTPS without downgrade, exact port, PSL eTLD+1 boundary without stripping `www.`), `TrustedBrowsers` verification (package name **and** active APK signing certificate SHA-256), and native app pins (`androidapp://<pkg>?sha256=<64-hex>`). An `androidapp://` binding without a pin never matches, and autofill never saves one, so a package name alone never selects a login. Unpinned bindings from imports are offered as "not verified for this app" in autofill and Credential Manager; filling one first asks the user to confirm the app and then pins the binding to its signing certificate. Dern queries launcher apps so it can read the certificate of any app the user opens.
- **Android 14+ Credential Manager (`DernCredentialProviderService`):** Supports passwords and WebAuthn passkeys without exposing secrets during `onBeginGetCredentialRequest`. `CredentialOriginVerifier` checks `CallingAppInfo.getOrigin` against `TrustedBrowsers` for privileged browsers, verifies `https://<rpId>/.well-known/assetlinks.json` (`verify_android_asset_links` -> `android:apk-key-hash:` origin) for native apps, and binds every passkey ceremony to a fresh `BiometricPrompt.CryptoObject` check (`verifyUserWithCrypto` -> `UV=1`).
- **Runtime integrity, export auth & PDS purge:** `IntegrityGuard` inspects debuggable flags, attached debuggers, `test-keys`, `su` paths, and APK signature digests locally, exposing an `AppAttestationProvider` hook for Play Integrity in release builds. Unencrypted plaintext and FIDO CXF exports require fresh `Protection` (`DeviceKey` or `Passphrase`) re-verification on disk (`ExportAuthorization`). Account Settings ("Danger Zone") and fresh-device onboarding support `preview_purge_pds*` / `purge_pds*` with exact typed-DID confirmation before wiping PDS records/owned spaces and clearing local Keystore/keyring/Turso state.

### 6.2 iOS (`ios/`)

- **Secure Enclave key wrapping (`SecureEnclaveVault`):** Seals the 32-byte keyring key using Apple Secure Enclave P-256 ECIES with `SecAccessControlCreateWithFlags` (`kSecAttrAccessibleWhenUnlockedThisDeviceOnly`, `.privateKeyUsage`, `.biometryCurrentSet` or `.userPresence`) and `kSecAttrSynchronizable = false` (never synced to iCloud Keychain), staged via `StagedDeviceKey`, plus a dedicated Secure Enclave UV key (`verifyUserForPasskeyCeremony`).
- **AutoFill Credential Provider (`DernCredentialProvider`):** `ASCredentialProviderViewController` provides passwords, WebAuthn passkeys (`ios:webcredentials:<rpId>` + hardware `UV=1`), and iOS 18+ TOTP codes. It refuses `provideCredentialWithoutUserInteraction` (`cancelWithUserInteractionRequired`) so biometric/passphrase verification is always enforced. Sensitive extension view state is wiped synchronously and `DernClient` locked on `protectedDataWillBecomeUnavailableNotification`, `NSExtensionHostDidEnterBackground`, `viewDidDisappear`, and when `autoLockTimeoutSeconds` expires on the extension idle timer (never relying on `viewDidDisappear` alone); `NSExtensionHostWillResignActive` only covers the contents, since the biometric sheet for the extension's own unlock also triggers it.
- **App Group, export auth, PDS purge & UI hardening:** Shared App Group container (`group.academy.rawkode.dern`) and Keychain Access Group (`academy.rawkode.dern.shared`) enforce `NSFileProtectionCompleteUnlessOpen` and `isExcludedFromBackup = true` (`AppGroupConfig`, never storing secrets in `UserDefaults`). `PrivacyShieldModifier` obscures contents when backgrounded, and `ClipboardManager` clears copied secrets on timeout or lock. Plaintext CSV exports are spreadsheet-safe by default on every client (a vault member could plant a formula in a shared item), and only an explicit exact option (`--exact` in the CLI, `exactCsv` on mobile) writes unneutralised values. Sensitive plaintext CSV/JSON and FIDO CXF exports re-verify `SecureEnclaveVault` (`unwrapDeviceKey` -> `.deviceKey`) or the local unlock passphrase (`.passphrase`) via `ExportAuthorization`, and Account/Onboarding UI expose PDS purge (`previewPurgePds*` / `purgePds*`) with exact typed-DID confirmation and local Secure Enclave/session reset.

### 6.3 Flutter client (removed)

The Flutter app was deleted in December 2026. Its protections moved to Rust, Robolectric/Compose and XCTest tests; [client conformance](client-conformance.md#flutter-tests-and-their-replacements) maps each one.

### 6.4 Shared session layer (`crates/dern-session`)

The rules every client enforces used to live in Dart, Kotlin, Swift and the Tauri backend, and they drifted (idle lock 300 s on mobile and 15 min in `dern-agent`, clipboard expiry 60 s and 30 s, three secret-field classifiers). `dern-session` holds one copy. It is sans-IO: no network, no file IO, no async runtime and no `UniFFI`; persistence goes through small traits the facade implements.

**Status.** Today `dern-mobile` uses `dern-session` for the wrong-secret limiter, its `Moment` boot-clock reading, the autofill match rules, the lock generation guard on every secret-returning call, the secret-field classification it exports, and, on a client made with `DernClient::with_session`, the session state machine: an idle task and a lazy check on every call lock it, lifecycle reports and OS lock and sleep feed it, the policy is sealed in the keyring, and every lock runs one fan-out (cancel the pending sign-in, refuse blocked approvals, then call the `LockListener`) and resets the screenshot opt-in. The legacy `DernClient::new` client, which the Flutter app uses, runs the same fan-out except that it keeps a pending sign-in: Flutter locks on every screen-off, also while set-up or the purge sign-in waits in the browser, and those flows have always survived it (`only_a_session_client_cancels_a_pending_sign_in_on_lock`). Its one visible change is that a lock while the set-up pairing code is on screen now refuses the pairing; without one, set-up still pairs (`legacy_set_up_pairs_unless_a_lock_comes_while_the_code_is_shown`). `dern-agent` maps its lock reasons to and from the shared ones. The native Android app constructs `with_session` (A09): Rust keeps its idle and background deadlines, every lock reaches Kotlin through the `LockListener`, and Kotlin only reports lifecycle, screen-off and activity (see *Session policy* below for the one window the app opens itself that is not a trip to the background). iOS adopts it in its own work package; the Flutter app keeps `new` until it is deleted. `dern-mobile` also issues and verifies re-authentication tickets with presence signatures and exposes ticket-taking variants of every gated call (WP-C4). The native Android app calls only those: its presence key is a Keystore P-256 key in the mode the device key allows, enrolled at set-up, on a device-key unlock and on the first re-authentication that finds none, and every gated call takes a ticket from its signature or from the passphrase (A31). The Flutter app and iOS keep the `Protection` re-authentication paths until they are deleted or adopt them. The rest is the policy the facades are **planned** to enforce: the clipboard record behind a Rust clipboard sink (WP-C3a), and all of it in the desktop core (WP-C6). The target-bound autofill release (`autofill_fill`, `autofill_fill_field`, `pin_app_binding`, `totp_code`), the caller-bound passkey origin (`CallerInfo`) and the website-icon opt-in and fetch are in `dern-mobile` (WP-C5); the native Android app's autofill, process-text and credential classes release secrets only through them and pass the caller as `CallerInfo`, with user verification from a presence-key signature over Rust's message (A30; the android task fails on a direct `item(` or `totpNow(` call there), while iOS credential code still reads items itself and the Flutter app's passkey `user_verified` flag stays client-supplied until they adopt them. Until each lands, the existing controls stay in force: the Flutter app's Dart idle timer and Kotlin background deadline, the Kotlin and Swift clipboard wipes, and, outside the native Android app, the current passphrase or device-key re-authentication paths. Each item below says what the shared rule is; the client conformance catalogue tracks when a client enforces it.

- **Boot clock.** Deadlines are measured on the boot clock (`CLOCK_BOOTTIME` on Linux and Android, `CLOCK_MONOTONIC` on Apple platforms, both of which count sleep), never on Rust `Instant` or the wall clock. A `Moment` carries both readings so a reboot or a moved wall clock is noticed. Without a boot clock, or when it goes backwards, the session fails closed and locks.
- **Session policy.** Idle lock 300 s by default, clamped to 30-3600 s; the app locks as soon as it is backgrounded unless the user opts in to staying unlocked in the background for at most the idle timeout. Screen-off, OS lock, protected data going away and system sleep always lock: they are inputs of the state machine, not policy fields, so no setting can turn them off. The policy deserialises through a clamp, so a tampered value cannot loosen it. Loosening the policy needs fresh re-authentication: a `LoosenPolicy` ticket (`set_session_policy_with_reauth`, which the native Android app uses), or, on the `Protection`-taking `set_session_policy` kept until the Flutter app is deleted, the current passphrase or device key, counted by the limiter; tightening never does. The policy is sealed in the keyring, so nobody can change it while locked. A binary older than the sealed policy drops it if it re-saves the keyring, and the client then falls back to its default (300 s idle, background grace 0): that loosens a policy tightened below the default, so it fails open, within the `dern-session` limits. It needs a downgrade on the same app data, which the app stores refuse; this is an accepted residual, not a protection. Deadlines live in memory only; a new process starts locked. A window the app itself opens over its main screen and waits on for a result (a document or contact picker, a sign-in Custom Tab, a Credential Manager passkey ceremony) is not a trip to the background: on Android, `DernApplication.expectForeignActivity` exempts the one main-activity stop that follows within 10 s, so an export, an import or a sign-in while unlocked can finish under the default grace of 0. The exemption is bounded: the idle deadline keeps running (activity in the other app's window never counts), screen-off still locks at once, and the next main-activity start or any lock ends it, so leaving Dern from such a window keeps it unlocked for at most the idle timeout (`SessionLockPathTest.aForeignActivityTheAppStartedIsNotATripToTheBackground`, `screenOffStillLocksWhileAForeignActivityCoversTheApp`).
- **Extension sessions.** An unlock from an autofill sheet, credential sheet, process-text or the iOS extension never extends the main app's deadline, and activity there never counts. Such a session lasts at most the idle timeout from its unlock, whatever the background grace, so a fill can finish. The main app takes it over on coming to the foreground only within the background grace counted from that unlock, as if the app had gone to the background at that moment: under the default grace of 0 it locks and the main app needs its own unlock. This is the stricter reading of a point the design left open (the Flutter app kept such a session when the main app opened); loosening it needs an owner decision and a change here.
- **Lock generation.** Every lock bumps a generation. Unlocks and every operation that returns a secret take a guard before they start and are refused (`"Dern is locked"`) if a lock ran in between, so lock beats unlock and no secret comes out after a lock. `dern-mobile` guards unlock, set-up and pairing, and refuses the result of `item`, item history and diffs, attachment downloads, generator history and every export when a lock ran while the call was in flight, on both constructors; the desktop core adopts it in WP-C6.
- **Wrong-secret limiter.** 5 free attempts, then 30 s doubling to 1 h, persisted and on the boot clock. A facade that keeps one limiter for the process also holds the count in memory, so deleting the persisted record does not reset it. `dern-mobile` uses it today; the desktop core adopts it for every protector in WP-C6.
- **Clipboard.** A 30 s expiry on every platform, not a setting. The kind of value, not the caller, decides whether a copy is sensitive (secret fields, pairing tickets, generator output, TOTP codes, Shamir shares). The record a facade persists holds only an opaque platform token and the deadline; the digest used for the ownership check is keyed with a per-process key and never written, so not even a hash of a short PIN reaches disk. A wipe spares a clip the user replaced and clears one whose owner is unknown. Facades adopt it in WP-C3a (mobile) and WP-C3c (desktop). The browser extension hands a copy to the agent, because a browser cannot mark a clip as concealed or wipe it later. On Linux the clip is marked sensitive with `wl-copy --sensitive` where that is available.
- **Re-authentication tickets.** A challenge for one scope (export, protection change, purge, add-device, owner grant, confirming an account, loosening the policy, deleting a passkey, revoking a device) and one DID; a proof signs `"dern-reauth-v1" || nonce || len(scope) || scope || did`, where `len(scope)` is one byte, so no scope name can run into the DID (the design's original form had no length byte; every presence signer, iOS and Android in WP-C4 included, signs the length-prefixed form). A ticket is single use, lasts 60 s on the boot clock and is void after any lock. An export challenge can record the user's risk acknowledgement, and the plaintext and CXF exports take it only from there, so it cannot be added after the proof.
- **Presence keys and proofs (WP-C4).** `dern-mobile` issues challenges (`begin_reauth`) and turns them into tickets (`complete_reauth`) for one of two proofs: the keyring passphrase, counted by the wrong-secret limiter, or a P-256 signature over the signed message by the device's presence key. The presence key is an auth-bound hardware key: on Android a Keystore key used through a `BiometricPrompt` `CryptoObject` (per use with `BIOMETRIC_STRONG | DEVICE_CREDENTIAL` on API 30+, per use biometric-only on API 28–29, and on API 30+ devices without class-3 biometrics the 15 s time-bound key with the prompt shown immediately before every signature), on iOS a Secure Enclave key with `.userPresence` or `.biometryCurrentSet`. Its public half is sealed in the keyring, so enrolling or replacing it needs the unlock secret (`enrol_presence_key`, or `unlock_enrolling_presence_key` on the first unlock after the upgrade); a keyring without one still opens, and an older binary that drops it fails closed, back to the passphrase. A device key the app already holds is never a proof. The nonce makes every signature post-date its challenge; with the time-bound key a signature can still come from a prompt up to 15 s before it, a residual window bounded by the platform and accepted. A failed proof spends the challenge. A ticket is redeemed against the active account's engine, and the operation it authorises runs on that same engine, so an account switch between the two cannot move the operation to an account the ticket was not issued for (a protection change refuses outright). The ticket-taking variants (`*_with_reauth`) gate exports, protection changes, purge, add-device, owner grants, `confirm_account`, passkey deletion and loosening the session policy; the `Protection`-taking variants stay until the Flutter app is deleted. `assert_passkey_with_presence` and `assert_passkey_for_caller_with_presence` set the passkey user-verified flag only from a presence signature over `"dern-passkey-uv-v1" || client_data_hash`; `create_passkey_for_caller_with_presence` sets it only from one over `"dern-passkey-uv-create-v1" || SHA-256(challenge)`, because a registration has no client-data hash before Rust builds `clientDataJSON`. No re-authentication message shares either prefix, and neither prefix is a prefix of the other, so a proof for one ceremony is never a proof for another. The `_for_caller_with_presence` calls take the origin from the verified caller in the same call, so a provider gets a Rust-derived origin and a proven UV together.
- **Desktop re-authentication (WP-C4).** The desktop core cannot get a presence proof from Secret Service, DPAPI or the Keychain protector: they release the keyring key without proving anyone is there. A backup export therefore takes a `ReauthInput`, the keyring passphrase (counted by the limiter) or a fresh FIDO2 user-verified assertion, and revoking a device or certifying one with the root key prompts the hardware key every time instead of reusing account keys the session holds.
- **Field, file, icon and autofill rules.** Secret-field classification defaults to secret, with derived and open-type values always secret and passkey private keys never revealable (exported by `dern-mobile` as `is_secret_field` and `secret_fields`). Attachment file names keep one safe component. Website icons are off until the user opts in (sealed in the keyring); they are fetched only for public `https` host names from URL bindings, only from the one icon service and its listed redirect hosts, at most three redirects, over the hardened client, kept only when the body is a PNG, JPEG, GIF, WebP or ICO image of at most 256 KiB (never SVG), cached in memory and dropped on every lock. The autofill match rules and the release check share one implementation, so `autofill_fill` cannot release a secret to a target the list would not have offered without the user's confirmation, which it records; a card needs a verified target and a confirmation for an `http` page. Which browsers may name a page (autofill) or state an origin (passkeys) is a versioned Rust table (`dern-session::browsers`), checked by package and signing certificate; the client passes the digests and Rust decides.

The property tests in `crates/dern-session/tests/properties.rs` and the `session` fuzz target check that no deadline is ever later than the policy allows, that a sheet's session never reaches the main app past the background grace, that a wall-clock change never changes a decision, and that OS lock and sleep always lock.

---

## 7. Watchtower, Unified Generator, Migration & Export Authorisation

### 7.1 Watchtower (`dern-watchtower`)

- **Privacy-preserving HIBP k-Anonymity (`hibp.rs`):** Disabled by default (`--offline`); when opted in (`--online-breach`), hashes passwords locally with SHA-1 in `Zeroizing` memory and sends only the first 5 uppercase hex characters to `GET /range/<prefix>` with `Add-Padding: true` (`2 MiB` response cap). All 35-character suffix comparisons stay local. Custom proxy `base_url`s enforce HTTPS and SSRF IP/hostname checks.
- **100% local hygiene & reuse (`audit.rs`):**
  - `audit_password`: checks length, dictionary words (with leetspeak normalisation), keyboard walks, repeat/sequence runs, character-class diversity, and effective entropy.
  - `ReuseDetector`: generates a fresh ephemeral 256-bit `HKDF-SHA256` key per audit run (`dern/watchtower/v1/reuse-hmac`) and compares `HMAC-SHA256` blinded digests in memory (`ZeroizeOnDrop`) so plaintext passwords or static hashes never cross vault boundaries.
  - URL & directory checks: flags `http://`-only or missing-HTTPS URLs (`audit_item_urls`) and matches eTLD+1 domains (`psl`) against bundled offline snapshots of `2fa.directory` and `passkeys.directory` (`MissingTwoFactor`, `PasskeyAvailable`) with zero browsing telemetry.
- **Dern lifecycle alerts:** Surfaces `NeedsRotation` items, `ExpiredDocument` / `ExpiringDocument` (`<= 30` days on cards, passports, driving licences), `ExpiredVaultGrant`, `RevokedDeviceAlert`, `UnconfirmedMember`, and `OAuthExpiring` sessions while honouring synced `WatchtowerDismissal` IDs in `.dern/index`.

### 7.2 Unified Generator & Encrypted History (`dern-core::generate`)

- Uses `OsRng` unbiased rejection sampling inside `Zeroizing` buffers for character passwords (`8..=128`), EFF Diceware passphrases (`3..=12` words), PINs (`4..=16` digits, rejecting sequential/repeated trivial PINs unless requested), API tokens (`hex`, `base64url`, `uuidv4`), and Ed25519 OpenSSH keys.
- Generated outputs can be recorded in Turso schema v4 `generator_history` (column-AEAD sealed, 30-day TTL `GENERATOR_HISTORY_TTL_SECS`) and inspected or cleared via `dern item generate --list-history` / `--clear-history`.

### 7.3 Importers, `.dern-backup` & Export Authorisation (`dern-import`, `dern-core::export_auth`)

- Supports 1Password (`.1pux` ZIP & CSV), Bitwarden/Vaultwarden (JSON & CSV), KeePassXC/KeePass2 (`.kdbx` v3/v4 + keyfile via `keepass::Database::open` guarded by pre-decryption `KDBX3`/`KDBX4` outer-header and bounds-checked `VariantDictionary` `ImportLimits`, then a bounded decrypt-and-inflate pass that rejects a payload or compressed `Meta/Binaries` entry inflating past `max_total_decompressed_bytes` before `keepass` decompresses it), Apple Passwords, Chrome, Edge, Firefox CSVs, `.env`, JSON secrets, FIDO CXF passkeys, and `.dern-backup`, with size/recursion limits (`ImportLimits`), dry-run `ImportPreview`, and conflict policies (`skip`, `rename`, `overwrite`, `merge`). An item from another password manager that the destination's CUE types refuse is imported as a `#Note` with its typed fields moved to custom fields (concealed unless known to be descriptive) and a `FallbackType` warning; `.env`, JSON, CXF and backup items keep their type and are refused instead. A file in a `.1pux` over `max_attachment_bytes` is left out, with an `OversizedEntrySkipped` warning and a field naming it, and the rest is imported. A vault of another account that cannot be read (its owner deleted it, say) does not stop an import that did not name it; an unreadable vault of this account does. A backup or export of every vault follows the same rule and lists what it left out.
- **`.dern-backup` format (`DERNBKP1`):** Seals vaults, items, passkeys, attachments, and history under Argon2id (`Argon2Params::DEFAULT`, bounded validation) + `HKDF-SHA256` (`dern/v1/backup-aead`) + `XChaCha20-Poly1305` with the unencrypted JSON `BackupHeader` bound in AEAD AAD. An archive over `MAX_BACKUP_BYTES` (512 MiB) is neither written nor read, so every backup written can be restored; `ImportLimits::mobile` restores up to 64 MiB.
- **Unified export authorisation (`dern_core::export_auth`):** Sensitive exports (`PlaintextCsv`, `PlaintextJson`, `FidoCxf`, `SshPrivateKey`) require an explicit `ExportAuthorization` token (`acknowledged_risk == true`, `reauthenticated_at > 0`, bounded clock skew `<= 60s`, freshness `<= 300s`) issued only after cryptographic local keyring/protector verification in CLI, `dern-import`, `dern-core::engine`, and `dern-mobile` (`export_plaintext_{csv,json}_authorized`, `export_passkeys_cxf_mode_authorized`).

### 7.4 PDS Purge & Account Reset (`dern-atproto`, `dern-cli`, `dern-mobile`)

- Both enrolled accounts (via `preview_purge_pds` / `purge_pds_and_reset` or `dern account purge-pds`) and fresh/uninitialized devices (via OAuth `preview_purge_pds_with_sign_in` / `purge_pds_with_sign_in` or `--handle`) can inspect and permanently remove Dern records left in the public repo by clients from before the identity space (`root`, `rootRotation`, `device`, `revocation`, with a delete-only OAuth scope), the identity space (deleted last, so an interrupted purge still leaves a verifiable account), owned vault spaces, pairing spaces, and the caller's own records inside shared spaces owned by others (leaving external owners' vaults intact), while requiring exact typed-DID / `--confirm <DID>` verification, revoking the OAuth session best-effort, and wiping local keyrings, hardware-wrapped keys, and Turso state when no profiles remain.

---

## 8. Enterprise, SSH, Passkeys & Developer Workflows

### 8.1 OpenSSH `SSH_AUTH_SOCK` Agent & Git `SSHSIG` (`dern-agent::ssh`)

- Parses unencrypted `openssh-key-v1` and PKCS#8 private keys strictly inside `Zeroizing` buffers (`MAX_OPENSSH_PEM_BYTES = 512 KiB`) and writes `SSHSIG` PEM armor using RustCrypto `ssh-key` (`0.7`). PKCS#8 is what a 1Password export holds; the public key is always derived, because 1Password tags the one it appends wrongly.
- Supports post-quantum hybrid **`ssh-mldsa44-ed25519`** (`ML-DSA-44` + `Ed25519`), `ssh-ed25519`, and `ecdsa-sha2-nistp256`; **`ssh-rsa` is explicitly deferred** under Dern's `no-rsa` policy (`AgentError::Unsupported`).
- Listens on a `0600` UID-checked Unix socket (`~/.local/state/dern/ssh-agent.sock` or `DERN_SSH_AUTH_SOCK`), bounding frames to `1 MiB` (`MAX_SSH_AGENT_FRAME_BYTES`).
- Returns `0` identities on `SSH_AGENTC_REQUEST_IDENTITIES` while `dern-agent` is locked, gates every `SSH_AGENTC_SIGN_REQUEST` through `SshSignPolicy` (`ApprovalHandler`), and supports `git config gpg.format = ssh` plus `SSHSIG` commit/payload signing (`dern ssh-agent git-config` / `sign-commit`).

### 8.2 Travel Mode (`dern-core::travel`, `specs/travel.qnt`)

- Vaults default to `safe_for_travel = false` (stored in `AccountIndex` and local encrypted `travel_state`).
- Mutating `safe_for_travel` is refused with `Error::TravelModeActive` while Travel Mode is enabled.
- `enable_travel_mode` atomically persists `travel_state` (`enabled = true`) and purges `snapshots`, `item_index`, `write_outbox`, `sync_cursors`, `rotation_plans`, in-memory `Engine::views`, and `index_cache` for every `!safe_for_travel` vault inside one database transaction, while blocking all open, sync, read, outbox, audit-log, and workload operations against excluded vaults (`view::build_scoped`).
- Non-secret `pins`, `item_marks`, `meta_heads`, and `revocations` are deliberately retained so disabling Travel Mode and re-syncing still defeats PDS rollback and revocation-withholding attacks.

### 8.3 Signed Tamper-Evident Audit Log (`dern-core::audit_log`)

- Appends `AuditEntry` records (`academy.rawkode.dern.audit`, `rkey = a<12-digit seq>`) with optimistic non-existence (`swapRecord: null`).
- Each entry binds `(ty, vault, seq, timestamp, action, actor, target, metadata, prev_hash)` in `Transcript("dern/v2/audit")`, chains `prev_hash = SHA-256(prev_entry_transcript || prev_sig)` (`None` at `seq == 0`), and carries an ML-DSA-65 signature from an active certified device of a vault member in that actor's own repo.
- `AuditChain::verify` enforces strict `0..N` continuity, vault scope, and actor device validity; `to_siem_record` exports verified SIEM JSONL (`academy.rawkode.dern.audit/v1`).
- Entries live in each author's own repo, so `seq` is unique only per repo. `AuditChain::verify_unordered` keeps every entry that verifies, on any branch, ordered by `seq` and entry hash, and reports forks (two entries at one `seq`), gaps (an entry whose predecessor is not listed, i.e. was deleted) and rejected entries as warnings. No member can push another member's entries out of the log or the SIEM export by forking it, and entries after a deleted one stay. New entries chain onto one head that every reader computes alike: the longest counted branch from genesis, the lowest entry hash on a tie, continuing across a gap of up to `MAX_AUDIT_GAP` missing entries so appends do not fork the log at a gap. `append_audit_event` publishes once; a concurrent append shows as a fork, with both events kept.
- An entry is checked against its signer's standing now, not the time it claims. An entry from a device revoked since, or from a former member, counts only when a later entry from a current member's active device chains over it; otherwise it is reported as unconfirmed. So a revocation does not break the log, and a revoked device or removed member cannot add entries.
- Each reader remembers the audit head it last verified (`RollbackStore::set_audit_high_water`, the `audit_heads` table). A later read whose listing no longer holds that entry fails with `Error::Rollback`, so deleting the newest entries is detected; a deleted middle entry shows to every reader as a gap. A listed entry that no longer verifies is reported, not treated as a deletion. Appending still works after such a deletion, without moving the remembered head, so the deletion keeps being reported until the operator accepts the log as it stands with `dern audit-log reset-head` (`Engine::reset_audit_head`). The remembered head is per device: a reader that never verified the log cannot detect a deleted tail.

### 8.4 M-of-N Shamir Recovery Shares (`dern-core::shamir`)

- Splits secrets (`<= 64 KiB`, `2 <= M <= N <= 16`) over `GF(256)` via `vsss-rs` constant-time, table-free AES polynomial (`0x11b`) arithmetic and `subtle::ConstantTimeEq`.
- Generates a 16-byte hiding commitment salt alongside secret shares so `< M` shares reveal zero information about the secret or commitment (`dern/v2/shamir-commit`), attaches per-share SHA-256 digests (`dern/v2/shamir-share`), verifies extra shares against the reconstructed polynomial on `combine_shares`, and supports sealing shares to trusted contacts (`RecoveryShareRecord`, `academy.rawkode.dern.recoveryShare`) with X-Wing + `XChaCha20-Poly1305` (`dern/v2/recovery-share-aad`) + ML-DSA-65 signatures (`dern/v2/recovery-share-sig`).

### 8.5 WebAuthn Level 3 Passkeys (`dern-core::passkey`)

- Implements `WebAuthn` Level 3 `create_credential` and `get_assertion` over `passkey-authenticator`, `passkey-crypto`, and `passkey-types`, with deterministic canonical CTAP2 CBOR validation (`ciborium`, `MAX_CBOR_DEPTH = 16`, length-first key order, duplicate-key rejection), `coset::CoseKey` parsing/encoding, ASN.1 DER (`pkcs8` / `der` / `spki` / `sec1`) key handling, `psl` RP/origin enforcement, and `ring` verification for imported `RS256` assertion-only credentials.
- Supports post-quantum **`ML-DSA-44` (`-48`)**, **`ML-DSA-65` (`-49`)**, and **`ML-DSA-87` (`-50`)** via COSE `AKP` (`kty = 7`, preferred when advertised in `pubKeyCredParams`) alongside `ES256` (`-7`) and `EdDSA` (`-8`), plus `ExportAuthorization`-gated FIDO CXF portability.

### 8.6 OIDC Workload Identity Federation & Kubernetes ESO (`dern-core::workload`)

- **Sans-IO JWT verification (`verify_oidc_jwt`):** Verifies `RS256` (`ring`, RSA modulus `>= 2048` bits) and `ES256` (`p256`) JWTs (`<= 64 KiB`) against caller-pinned `JwkSet`s with zero network I/O, rejecting `alg=none`, unsupported `crit` headers, missing/unmatched `kid`, and invalid `iss`/`aud`/`sub`/`exp`/`nbf` claims (`MAX_CLOCK_SKEW_SECS = 300`).
- **Policy evaluation & delivery:** Matches verified claims against `WorkloadPolicy` rules to mint short-lived ephemeral machine bundles (`issue_workload_bundle`), render Kubernetes External Secrets Operator `SecretStore` and `ExternalSecret` YAML manifests (`k8s-manifest`), and serve `academy.rawkode.dern.workload.v1` JSON webhook payloads (`secret-provider`), always enforcing `env_policy::validate_env`.

---

## 9. Verification Matrix & Residual Risks

### 9.1 Multi-Layer Verification Matrix

| Security Property / Component | Unit & KAT Tests | Scenario & Property Tests | Quint Formal Models (`specs/`) | Fuzz Targets (`fuzz/`) |
| --- | --- | --- | --- | --- |
| PQ crypto, transcripts, padding, PRF | `dern-core` (`kat.rs`, `crypto.rs`, `recovery_prf.rs`) | `properties.rs`, engine recovery tests | — | `parsers` (registration key, unb64) |
| Cert chains, duplicates, root rotation, CRLs | `cert.rs`, `bundle.rs` | `engine/tests.rs`, `properties.rs` | `certs.qnt` (`CASCADE`, duplicates, `verifyChain`, `RootRotationRecord`, withholding) | `cert`, `bundle` |
| Membership log forks, withholding, create-only rkey races | `membership.rs` | `properties.rs` (subset/order independence) | `membershiplog.qnt` (`seen`, failed rotation, PDS withholding, stale writes) | `view` |
| 4-step key rotation, crash/resume, expiry | `rotation.rs`, `engine/tests.rs` | `engine/tests.rs` (crash/resume, racing writers, expiry) | `membership.qnt` (4-step FSM, crash, racing writes, post-expiry) | `view` |
| Rollback marks, name shadowing, machine guard | `view.rs`, `bundle.rs` | `engine/tests.rs`, `properties.rs` | `rollback.qnt` (multi-item shadowing, offline cache, `ReplayGuard`) | `view`, `bundle` |
| Pairing AEAD, SAS, `expected_did`, chains | `pairing.rs`, `dern-pairing` | `pairing.rs`, `dern-pairing` tests | `pairing.qnt` (`Certifier::Device`, dual `AwaitingApproval`, committed joiner nonce, root bound into the code, `expected_did`, auth `Reject`) | `pairing`, `parsers` |
| Travel Mode purge, policy lock, mark retention | `travel.rs`, `engine/sync.rs`, `trust.rs` | `engine/tests.rs`, `travel.rs` CLI tests | `travel.qnt` (`PURGE_ON_ENABLE`, `LOCK_POLICY_WHILE_TRAVELING`, preserved `item_marks`) | `store` (`travel_state`) |
| CUE in-memory overlay, isolation, redaction | `dern-cue` (`backend.rs` overlay/budget/disk tests, `golden_tests.rs` Go-parity fixture) | `evaluator.rs` proptests (`cue_string`) | — | `items` |
| Turso column AEAD, v1->v4 migration, Keyring | `dern-store` (`trust.rs`, `keyring.rs`) | Migration, corruption, concurrency tests | — | `store`, `parsers` |
| `dern-agent`, SSH (`ssh-mldsa44-ed25519`), `dern-nmh` | `dern-agent` (`agent_tests`, `nmh_bin`, `ssh`, `protectors`) | Daemon lock/sleep-jump, `ssh-keygen`/`git`, NMH tests | — | — |
| Watchtower, generator, `.dern-backup`, `keepass` KDBX, `export_auth`, `totp-rs` | `dern-watchtower`, `dern-import`, `totp.rs`, `export_auth.rs`, `generate.rs` | `dern-import/tests/integration.rs`, HIBP/reuse tests | — | `parsers` (`totp`, `export_auth`, `inspect_dern_backup`) |
| Audit log, `vsss-rs` GF(256) Shamir, OIDC JWT & K8s ESO | `audit_log.rs`, `shamir.rs`, `workload.rs` | `properties.rs`, CLI integration tests | — | `parsers` (`AuditEntry`, `ShamirShare`, `combine_shares`, `RecoveryShareRecord`, `JwkSet`/`verify_oidc_jwt`) |
| DID/handle/OAuth/SSRF/DNS anchor/PDS purge/WebAuthn (`ML-DSA`/CBOR/COSE) | `dern-atproto`, `passkey.rs`, `env_policy.rs` | `dern-atproto` devnet, `scripts/e2e.sh`, `oauth-e2e.mjs`, `dern account purge-pds` | — | `atproto`, `parsers` (`passkey` ML-DSA/CBOR/COSE/PKCS#8/CXF) |
| Shared client session policy (`dern-session`) | `policy.rs`, `attempts.rs`, `clipboard.rs`, `reauth.rs`, `fields.rs`, `icons.rs`, `autofill.rs`, `browsers.rs` | `tests/properties.rs` (deadlines, wall-clock independence, tickets, clipboard, attempt floor) | — | `session` |
| Desktop, Extension, Android & iOS clients | `apps/desktop`, `apps/extension` (Vitest), `dern-mobile`, `android/`, `ios/Tests` | `desktop_backend.rs`, Extension WebAuthn/NMH/Shadow DOM, Flutter MethodChannel, Android/iOS PDS purge & export auth | — | — |

### 9.2 Known Limitations & Residual Risks

- **Metadata leakage:** PDS operators still observe account DIDs, space membership lists, record counts, padded ciphertext sizes (up to 256 KiB), and write timestamps.
- **No external audit:** The protocol, CUE evaluation (including rscue), and client apps have undergone internal review, formal modelling, property testing, and fuzzing, not an external third-party cryptographic audit.
- **Multi-process OAuth refresh:** `dern` commands that share a home take an exclusive file lock (`oauth-refresh.lock`) for each refresh and first adopt any grant another process already rotated into the keyring (`SharedGrant`), so concurrent CLI runs no longer spend one refresh token twice. The desktop app, `dern-agent` and the mobile clients each keep a single in-process singleflight; running the agent and the desktop app on one keyring at once can still race.
- **Out-of-band anchor hygiene:** Trust ultimately hinges on users verifying `TrustAnchor` fingerprints (or the six-digit code from `dern contacts verify`) before confirming contacts or joining shared vaults.
- **Endpoint compromise:** While unlocked in memory, local OS compromises can inspect process memory or hijack inputs; keyring sealing relies on OS/hardware protectors (Android Keystore/StrongBox, Apple Secure Enclave, OS keychains, FIDO2 `hmac-secret`), while post-quantum `Signer`/`Opener` traits remain modular for future hardware PQ bindings.
