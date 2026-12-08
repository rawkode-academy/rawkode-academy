# Dern Security Design & Architecture Whitepaper

> **Status:** Prototype — not yet independently audited by an external cryptography firm. Do not rely on it for production high-value secrets until reviewed.

Dern (Scots for *secret* or *hidden*) is a post-quantum, end-to-end encrypted password and secrets manager built on a sans-IO hexagonal core (`dern-core`) with [atproto spaces](https://atproto.com/guides/spaces) as its identity, sharing, and synchronization transport.

---

## 1. System Architecture & Threat Model

### 1.1 Architectural Boundaries

```text
                ┌──────────────────────────── dern / Android ──────────────────────────┐
                │  CLI & Android UI → Engine<AtprotoNetwork, TursoTrustStore, Clock>   │
                └──────┬──────────────────────┬───────────────────────┬────────────────┘
                       │                      │                       │
          ┌────────────▼─────────┐  ┌─────────▼──────────┐  ┌─────────▼──────────┐
          │     dern-atproto     │  │     dern-store     │  │    dern-pairing    │
          │ Directory, Publisher,│  │ TursoTrustStore    │  │ MailboxChannel,    │
          │ VaultTransport, OAuth│  │ (AEGIS-256 + col   │  │ Sponsor/Joiner     │
          │ DPoP, SSRF guards    │  │  AEAD), Keyring    │  │ drivers            │
          └────────────┬─────────┘  └─────────┬──────────┘  └─────────┬──────────┘
                       └──────────────────────┼───────────────────────┘
                                   ┌──────────▼───────────┐
                                   │      dern-core       │
                                   │ crypto · records     │
                                   │ ports · engine · FSMs│
                                   └──────────┬───────────┘
                                              │
                                   ┌──────────▼───────────┐
                                   │  dern-cue / bridge   │
                                   │  Go cue/load Overlay │
                                   └──────────────────────┘
```

`dern-core` performs zero network, disk, or clock I/O. Every external dependency sits behind an explicit trait in `dern-core::ports` (`Directory`, `Publisher`, `VaultTransport`, `PairingMailbox`, `TrustStore`, `Evaluator`, `Clock`, `Signer`, `Opener`), allowing deterministic unit, property, and adversarial scenario testing without network dependencies.

### 1.2 Adversary Model & Trust Assumptions

Dern operates under a **zero-trust storage & transport model**:

| Component | Trust Level | Assumed Capabilities / Threats |
| --- | --- | --- |
| **PDS & atproto transport** | **Untrusted** | Reads all stored ciphertext and metadata; modifies, reorders, duplicates, backdates, or withholds any record (`RootRecord`, `DeviceRecord`, `RevocationRecord`, `MetaRecord`, `EnvelopeRecord`, `ItemRecord`, `PairingMessage`); serves stale snapshots or removed members' repos ("leaky host"); breaks TLS/ES256/P-256 classical auth (including post-quantum "harvest now, decrypt later"). |
| **Pairing network / ticket carrier** | **Untrusted** | Observes, drops, replays, reorders, or injects pairing mailbox messages; may observe a leaked pairing QR/ticket out of band. |
| **Vault non-owner writers** | **Constrained** | Hold valid device keys and current vault epoch keys; may write malformed item types, attempt CUE/env injection, collide on owner item names, write after grant expiry, or race concurrent rotations. |
| **Vault co-owners** | **Constrained** | May wrap keys for members during valid epochs, but only the vault **authority** (the DID in `VaultRef`) may sign `MembershipLog` mutations. |
| **Local disk / storage engine** | **Untrusted at rest** | Subject to offline filesystem inspection, database page/column inspection, and backup leaks when the device is locked or key material is rotated. |
| **Client endpoint (while unlocked)** | **Trusted TCB** | The local OS process, memory, and local clock (`SystemClock`) while the user has unlocked the keyring are trusted. Hardened via `unsafe_code = "forbid"` (except audited FFI in `dern-cue-bridge` and UniFFI macro scaffolding in `dern-mobile`), `Zeroize` / `ZeroizeOnDrop`, `PR_SET_DUMPABLE=0`, `RLIMIT_CORE=0`, and strict file permissions (`0700`/`0600`). |

---

## 2. Cryptographic Primitives, Key Hierarchy & Domain Separation

### 2.1 Primitives

Dern uses **no classical signatures** anywhere and **only hybrid post-quantum key encapsulation**:

| Role | Primitive & Parameters | Details |
| --- | --- | --- |
| **Digital signatures** | **ML-DSA-65** (FIPS 204) | Context string `b"dern/v1"`. Production code signs exclusively via `&dyn Signer` (`Signer::sign`), which invokes FIPS 204 **hedged/randomized signing** (`sign_randomized` with OS CSPRNG) for fault-injection resilience. Inherent `MlDsaKey::sign_deterministic` is preserved solely for known-answer tests (`tests/kat.rs`). |
| **Key encapsulation (KEM)** | **X-Wing** (`ML-KEM-768` + X25519, IETF draft-06) | Hybrid security: remains IND-CCA2 secure if either ML-KEM-768 or X25519 holds. Single-use symmetric key derived via `HKDF-SHA256` (`dern/v1/kem-dem` + `info`) over `(shared_secret, enc)`, followed by `ChaCha20-Poly1305` with an all-zero 96-bit nonce (safe because each X-Wing encapsulation derives a fresh one-time key). |
| **Symmetric AEAD** | **XChaCha20-Poly1305** | 256-bit keys and fresh random 192-bit OS-CSPRNG nonces per encryption; preserves 128-bit security margin against Grover's algorithm and eliminates nonce collision risk across devices. |
| **KDF / Subkey derivation** | **HKDF-SHA256** & **Argon2id** | Domain-separated key derivation (`dern/v1/*`, `dern/v2/*`). Password stretching uses Argon2id (`64 MiB`, `t=3`, `p=1` default; enforced untrusted bounds `16 MiB..=1 GiB`, `t=1..=100`, `p=1..=16`). |
| **Local database encryption** | **Turso AEGIS-256** + **XChaCha20-Poly1305 column AEAD** | Dual-layer encryption at rest (storage engine + application layer; see Section 7.2). |

### 2.2 Canonical Transcripts & AAD Binding

Dern **never** hashes, signs, or authenticates raw JSON strings. A PDS can re-order JSON keys or re-encode whitespace; therefore every signature and AEAD associated-data tag is computed over a `dern_core::encoding::Transcript`:

- A `Transcript` starts with `("domain", <domain_string>)` and appends `(label, value)` pairs where every field is length-prefixed as big-endian `u32`: `u32::to_be_bytes(len) || bytes`.
- Optional fields use `append_opt` (`tag = 0` for absent, `tag = 1 || len || value` for present), preventing ambiguity between absent and empty values.
- Domain separators include:
  - Public identity & recovery: `dern/v1/root`, `dern/v1/device`, `dern/v1/device-vouched`, `dern/v1/revocation`, `dern/v2/root-rotation`, `dern/v2/recovery`, `dern/v2/recovery-aad`
  - Vaults & KEM: `dern/v1/kem-dem`, `dern/v1/meta-name`, `dern/v1/meta`, `dern/v1/envelope-rkey`, `dern/v1/envelope-context`, `dern/v1/envelope`, `dern/v1/item`, `dern/v1/item-aad`
  - Pairing: `dern/v1/pairing-session`, `dern/v1/pairing-aead`, `dern/v1/pairing-aad`, `dern/v1/pairing-sas`, `dern/v1/pairing-hello`, `dern/v1/pairing-challenge`, `dern/v1/pairing-welcome`
  - Machine delivery & CRLs: `dern/v1/bundle-context`, `dern/v1/bundle`, `dern/v2/crl-root`, `dern/v2/crl-device`
  - Local storage: `dern/v2/turso-col`, `dern/v2/turso-col-aad`, `dern/v2/known-vault-tag`, `dern/v2/keyring`

### 2.3 Key Hierarchy

```mermaid
flowchart TD
    PW["Master Password (memorized)"] --> ARGON["Argon2id (salt = HKDF('dern/v2/pwhash', did || salt))"]
    SK["SecretKey DERN-A1-... (128-bit random)"] --> MUK["HKDF-SHA256('dern/v2/muk') -> MUK"]
    ARGON --> MUK
    MUK --> REC["RecoveryRecord (XChaCha20-Poly1305, signed by RootKey)"]
    KIT["Legacy RecoveryKit (256-bit hex)"] --> ACCT["AccountKeys (ML-DSA-65 RootKey + X-Wing AccountKey)"]
    REC --> ACCT

    ACCT -->|RootKey signs| D1["DeviceKeys (Full / Machine: ML-DSA-65 + X-Wing)"]
    D1 -->|Full device vouches| D2["DeviceKeys (Vouched Full / Machine)"]
    ACCT -->|AccountKey receives| ENV_A["Account VaultKey Envelopes"]
    D1 -->|Device KEM receives| ENV_D["Device VaultKey Envelopes"]
    ENV_A --> VK["VaultKey (256-bit symmetric)"]
    ENV_D --> VK
    VK -->|XChaCha20-Poly1305| ITEM["ItemPlaintext (padded to 256B..64KiB) + Vault Name"]
```

Crucially, **enrolled devices never store `AccountKeys`** (`RootKey` or `AccountKey` private halves). A compromised laptop can write to vaults it has envelopes for and can vouch for new devices, **but cannot revoke devices, cannot mint root rotations, and cannot recover other devices' vaults without the recovery secret**.

---

## 3. Two-Secret Key Derivation (2SKD), Emergency Kit & Root Key Rotation

### 3.1 2SKD (`SecretKey` + Master Password)

New accounts protect their `AccountKeys` with **Two-Secret Key Derivation (2SKD)** (`dern_core::recovery`):

1. **Secret Key (`SecretKey`)**: 128-bit OS-CSPRNG secret formatted as `DERN-A1-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX` using Crockford Base32 (26 data symbols with verified 2 zero padding bits) and a 30-bit Bech32m BCH checksum (`hrp = "dern-a1"`). The alphabet uses exclusively QR Alphanumeric characters for compact QR encoding and resilient manual entry (`I/L -> 1`, `O -> 0` normalization; invalid checksums or non-canonical padding bits rejected).
2. **Master Unlock Key (`MUK`)**:
   ```text
   pwhash_salt = HKDF-SHA256(salt = "dern/v2/pwhash", ikm = Transcript(did, salt), info = "dern/v2/pwhash")
   pwhash      = Argon2id(master_password, pwhash_salt, m_cost, t_cost, p_cost)
   MUK         = HKDF-SHA256(salt = "dern/v2/muk", ikm = pwhash || secret_key, info = "dern/v2/muk")
   ```
3. **Signed Recovery Record (`academy.rawkode.dern.recovery`)**: `AccountKeys` (64-byte root + KEM seeds) are sealed under `MUK` with XChaCha20-Poly1305, binding `(did, rootKey, createdAt, salt, mCost, tCost, pCost)` in AEAD AAD (`dern/v2/recovery-aad`), and signed by the account's `RootKey` (`dern/v2/recovery`).
   - **Pre-KDF DoS mitigation**: `open_recovery` verifies `expected_did`, `expected_root`, `Argon2Params::validate()`, and the **ML-DSA-65 signature** *before* executing Argon2id, preventing an untrusted PDS from forcing expensive KDF computations or parameter tampering.
   - **Password / Secret Key rotation without vault re-encryption**: `rewrap_recovery` and `rewrap_recovery_with_secret_key` unwrap `AccountKeys` with the old `MUK` and seal a fresh `RecoveryRecord` under a new salt and new `MUK`, leaving all vault keys untouched.
4. **Emergency Kit PDF (`emergency_kit_pdf`)**: Generates a self-contained PDF 1.4 document with handle, DID, root fingerprint, formatted `DERN-A1-...` key, QR code, and a blank hand-write-in box for the Master Password (which is never written digitally into the PDF).

### 3.2 Root & Account Key Rotation (`RootRotationRecord`)

If `AccountKeys` need rotation (e.g., suspected kit exposure or scheduled hygiene), `Engine::rotate_root_key` / `rotate_root_key_2skd`:

1. Signs a `RootRotationRecord` (`academy.rawkode.dern.rootRotation`, `rkey = r<seq>`) using the **old root key**, committing to `(did, seq, old_root_key, new_root_key, new_account_key, rotated_at)`.
2. Publishes the new `RootRecord`, re-certifies active unrevoked devices under the new root key, re-wraps active vaults' current keys to the new `AccountKey`, and seals a fresh `RecoveryRecord` (for 2SKD).
3. Verifying clients (`VerifiedAccount::verify`) accept the new `RootRecord` **only** if a valid, unbroken chain of signed `RootRotationRecord` transitions connects the locally pinned `expected_old` root key to `new_root_key`. Once verified, `TrustStore::set_pinned_root(did, expected_old, new_key)` atomically compares-and-swaps the pin (`Error::RootKeyChanged` if the stored pin matches neither `expected_old` nor `new_key`), preserving all locally `remembered` revocations across the rotation.

---

## 4. Identity Verification, Certificates & Revocation

### 4.1 Trust Anchors & Out-of-Band Verification

- **No silent TOFU for third parties**: Every account's root key is identified by `<did>#<sha256_hex(root_key)>` (`TrustAnchor`). Sharing a vault or opening a shared vault refuses unconfirmed authorities unless the user explicitly verifies the fingerprint out of band (`confirm_account`, `join_vault --trust`).
- **DNS TXT anchor verification (`_dern.<handle>`)**: Clients can optionally cross-check fingerprints via DNS-over-HTTPS (`resolve_dns_anchor`, `parse_dns_anchor_txt`), rejecting conflicting TXT records or forbidden DIDs.
- **Encrypted contact synchronization (`dern.contacts`)**: Confirmed contacts (`did -> root_fingerprint`) are stored in an owner-only internal item (`CONTACTS_ITEM_ID`) inside the user's encrypted Personal vault and automatically imported across the user's devices on sync (`sync_contacts`).

### 4.2 Certificate Chains & Revocations (`cert.rs`)

- **Ordered first-valid-wins admission**: `cert::reachable` processes `DeviceRecord`s in list order; the first valid certificate for a `device_id` whose issuer is anchored (`root` or an already-admitted `DeviceKind::Full` device) wins, preventing an attacker or malicious PDS from injecting conflicting certificates for an existing `device_id`. `verify_chain` additionally checks that the resolved `(public, name, kind)` matches the presented leaf.
- **Cascading revocation**: Revoking a device (`RevocationRecord` signed by the root key, or any root along a verified rotation chain) revokes that device **and transitively every device it vouched for**, regardless of signing timestamps.
- **PDS withholding resistance**: Once a client observes a revocation for a confirmed account, it persists it in `TrustStore::remember_revocations`. Even if a compromised PDS later omits the `RevocationRecord`, the client keeps the device revoked forever.
- **Offline chain check vs CRLs**: `verify_chain` (used by pairing joiners and machine bundle verification) runs offline without PDS access (`revocations = []`). To close this window for machines, owners can issue short-lived `SignedCrl` snapshots (`academy.rawkode.dern.crl`) verified via `bundle::verify_crl` and `bundle::open_with_crl`.

---

## 5. Vault Confidentiality, Membership Log & Crash-Resumable Rotation

### 5.1 Membership Log (`MembershipLog`)

Each vault's membership and epoch history is a hash-chained log of `MetaRecord` entries (`seq = 0, 1, ...`, `rkey = s<seq>`):

- **Authority-only writes**: Only the vault's authority DID (`VaultRef::authority()`) may sign membership log entries (`HARDENED` rule), and entries must live in the authority's own repo with strictly sorted member DIDs. Co-owners can wrap keys for members within an epoch, but cannot fork membership.
- **Fork resolution & rollback resistance**: When the authority's own devices race or a malicious PDS presents forks, `MembershipLog::verify` selects deterministically:
  1. Any entry along this device's previously accepted head (`meta_high_water`, `seen`), refusing with `Error::Rollback` if that history is missing or broken.
  2. Otherwise, the branch anchored by an active unrevoked device with greatest depth (`height`), breaking ties by highest SHA-256 digest.
  - Because an entry signed by a since-revoked device remains valid once an active device chains over it, revoking a vault's creator device does not brick the vault. If a post-revocation rotation failed partway, returning devices with `seen` keep working until an active device rotates, while fresh devices refuse unanchored revoked heads.

### 5.2 4-Step Non-Atomic Key Rotation & Crash Recovery

When removing a member, demoting a writer/co-owner, revoking a device, or sweeping expired grants, `Rotation` advances through four ordered steps:

```text
Planned ─▶ RevokingAccess ─▶ WrappingKeys ─▶ Reencrypting ─▶ Activating ─▶ Done
```

1. **Crash persistence**: Before executing each effect, `Engine::drive_rotation` persists the `Rotation` state (including the generated `new_key: VaultKey`) into `TrustStore::save_rotation` (encrypted with column AEAD). On restart, `resume_rotation` / `rotate` / `unshare` / `sweep` reloads the persisted plan and resumes from the interrupted step without generating conflicting keys or leaving half-rotated epochs.
2. **Pre-Activate delta re-sync**: Because writers still hold the old epoch key until `Activating` publishes the new `MetaRecord`, concurrent writes can land under the old epoch while `Reencrypting` is running. Right before publishing the `Activating` entry, `execute_rotation_step` re-syncs the vault (`open_vault`) and re-encrypts any updated items into `new_epoch` at a strictly higher version (`reencrypt_delta_items`), ensuring zero lost writes and preventing version rollbacks across epochs.

### 5.3 Item Integrity, Expiry, Rollback Protection & CUE Isolation

- **Per-item version chain**: Every `ItemRecord` is encrypted under the active `VaultKey` (XChaCha20-Poly1305 with `VaultRef`, `item_id`, `epoch`, `version`, `prev`, `created_at`, and `AuthorRef` bound in `dern/v1/item-aad`), padded to fixed buckets (256 B, 1 KiB, 4 KiB, 16 KiB, 64 KiB), and signed by the writing device. Versions must chain by `prev` digest (`version < 2^48`), except owners may rebase during rotation or repair.
- **Expiry enforcement**: Grants carry `expires_at` in `MetaRecord`. `ItemRecord::created_at` is signed and authenticated inside AEAD AAD; `view::build` compares both `created_at` and the verifier's `ViewContext::now` against member expiries for that epoch, rejecting post-expiry writes even before an owner runs `sweep` / `sweep_auto`.
- **Name-collision precedence**: `VaultView::items` resolves live items by `item_id` first, then resolves name collisions in favor of **Owner-authored items over non-owner writer items** (breaking ties by lowest `item_id`), preventing a writer from shadowing an owner's item or `.dern/config`.
- **High-water rollback protection**: `TrustStore` persists `item_marks` `(version, epoch, digest)` and `meta_heads` `(seq, digest)` monotonically. Older versions, epoch rollbacks, or competing digests below the accepted mark are refused.
- **CUE evaluation & quarantine**: `dern-cue-bridge` evaluates vault configs purely in memory via Go `cue/load` `Config.Overlay` (zero plaintext files on disk; external registry imports off by default and pinned by `cue.mod/sum.cue` when opted in). Item types must be valid CUE definitions (`#Name`) or reserved internal types (`dern.config`, `dern.link`, `dern.contacts`), values reach CUE only via escaped ASCII literals (`cue_string`), secret field values are redacted from CUE error output (`redact_secrets`), and `evaluate_isolated` quarantines malformed non-owner writer items with warnings rather than DoS-ing the vault.

---

## 6. Device Pairing & Machine Delivery

### 6.1 Device Pairing (`dern-core::pairing`, `dern-pairing`)

- **Ticket & private mailbox**: A `PairingTicket` (`dernpair:...`) carries a 256-bit `PairingSecret`, optional expiry (`expires_at`), and optional `did_hint`. Devices derive an unlinkable mailbox `session_id = HKDF(secret, "dern/v1/pairing-session")` in space `academy.rawkode.dern.pairing`.
- **AEAD over every mailbox message**: Every `PairingPayload` (`Hello`, `Challenge`, `Welcome`, `Ack`, and `Reject`) is sealed with XChaCha20-Poly1305 under `HKDF(secret, "dern/v1/pairing-aead")`, binding `(session_id, from, seq)` in `dern/v1/pairing-aad`. A PDS or ticket-less attacker cannot read device metadata, inject messages, or spoof `Reject`.
- **Challenge-bound SAS & dual-screen confirmation**: The sponsor generates a random 32-byte challenge nonce *after* receiving `Hello` (`Challenge { nonce, hello_digest }`). Both devices display the 8-digit SAS derived via `HKDF(ikm = secret, salt = challenge_transcript.digest(), "dern/v1/pairing-sas")`. **Both** `Sponsor` and `Joiner` transition through explicit `AwaitingApproval` states; `Joiner::on_welcome` verifies `did == expected_did`, `challenge_digest`, and `cert::verify_chain` (supporting both `Certifier::Root` and `Certifier::Device` vouch chains) before persisting identity or pinning the root key.

### 6.2 Machine Bundles & Environment Policy

- **Offline machine trust**: Machines have no atproto account; they hold an ML-DSA-65 + X-Wing keypair (`0600`, non-symlink) and a pinned `TrustAnchor` (`<did>#<fp>`).
- **Bundle sealing & opening**: Only `DeviceKind::Full` devices may seal `Bundle`s (`academy.rawkode.dern.bundle`, default TTL 1h, max 7d). `bundle::open_with_crl` verifies:
  1. Optional `SignedCrl` (`verify_crl`, rejecting bundles whose issuer device, issuer chain, or recipient is revoked);
  2. Optional `allowed_issuers` device ID allowlist;
  3. Certificate chain to the pinned `TrustAnchor` (`cert::verify_chain`, requiring `Full` issuer);
  4. ML-DSA-65 signature over `dern/v1/bundle`, expiry/skew bounds (`MAX_SKEW = 300s`), X-Wing KEM decryption, and `env_policy::validate_env`;
  5. Persistent `ReplayGuard` (under `fd-lock`): locks the machine to its first vault and strictly enforces monotonic `(epoch, issued_at, digest)` (refusing epoch rollbacks, older timestamps, and same-second different-digest swaps).
- **Environment variable policy (`env_policy`)**: Fail-closed rejection of NUL bytes, invalid identifier names, `DERN_*` variables, and execution-hijacking variables (`PATH`, `HOME`, `LD_*`, `DYLD_*`, `OPENSSL_*`, `GIT_*`, `SSH_*`, `PYTHON*`, `NODE_*`, `CARGO_*`, proxy/TLS overrides, etc., allowing only narrow registry tokens such as `NPM_TOKEN`, `CARGO_REGISTRY_TOKEN`). Secret buffers are zeroized prior to `exec`.

---

## 7. Storage Hardening & Network/Platform Controls

### 7.1 Keyring (`dern-store::keyring`)

- Keyring files (`keyring.json`) are locked exclusively via `fd-lock`, written via `0600` temp file + atomic rename, and opened refusing symlinks (`O_NOFOLLOW` on Unix).
- Sealed with `PassphraseProtector` (Argon2id + XChaCha20-Poly1305) or `DeviceKeyProtector` (hardware/Keystore-wrapped 256-bit key + XChaCha20-Poly1305), binding format version (`2`), scheme name, and Argon2id salt/cost parameters via `Transcript("dern/v2/keyring")` in AAD.

### 7.2 Turso Defense-in-Depth (`dern-store::trust`)

`TursoTrustStore` combines two independent cryptographic layers:

1. **Storage engine layer**: Turso native AEGIS-256 database encryption under `db_key` (`0700` state directory, `0600` DB/WAL/SHM/journal files).
2. **Application-layer column AEAD (schema v2)**: A dedicated column subkey `col_key = HKDF-SHA256(db_key, "dern/v2/turso-col")` seals sensitive blobs across all tables (`pins`, `item_marks`, `meta_heads`, `revocations`, `snapshots`, `known_vaults`, `accounts`, `rotation_plans`) using XChaCha20-Poly1305 (`nonce || ciphertext+tag`).
   - Every cell's AAD (`Transcript("dern/v2/turso-col-aad")`) binds `(table, row_key, schema_version)`. Cross-table moves, row swaps between DIDs/vaults, bitflips, or version downgrades fail AEAD authentication.
   - `item_marks` and `meta_heads` seal `(version, epoch, digest)` and `(seq, digest)` inside the authenticated blob and cross-check them against the SQL integer columns on read, detecting SQL-level integer rollbacks.
   - `known_vaults` keys rows by a secret keyed digest (`Transcript("dern/v2/known-vault-tag")`) so vault URIs never appear in plaintext.
   - **Transactional migrations**: Opening a legacy schema v1 database runs `migrate_v1_to_v2` inside a single `Immediate` SQLite transaction, migrating every row to v2 AEAD columns before updating `PRAGMA user_version = 2` (any failure rolls back cleanly leaving v1 intact).

### 7.3 Network, OAuth & Mobile Guards

- **OAuth & XRPC (`dern-atproto`)**: Loopback OAuth client enforcing PAR (`require_pushed_authorization_requests`), PKCE `S256`, ES256 DPoP proofs + nonces, RFC 9207 `iss` verification, singleflight refresh coalescing, `OAuthGrant` subject/scope checks, strict DID (`did:plc:`/`did:web:`) and handle validation, HTTP `Host` + constant-time `state` callback validation, `Policy::none()` (no redirects), bounded response sizes, and an SSRF DNS resolver blocking loopback/private/link-local/cloud-metadata IPs in production (`allow_insecure_local = false`).
- **Android (`dern-mobile` & Kotlin UI)**: Biometric/credential-gated Android Keystore AES-256-GCM wrapping key (StrongBox when available) with staged alias rotation; `FLAG_SECURE` & overlay protection; 5-minute background and screen-off auto-lock; sensitive clipboard flags with auto-clear; strict autofill matching preserving HTTPS without downgrades, matching ports and PSL eTLD+1 boundaries, and pinning Android apps by `androidapp://<pkg>?sha256=<hex>`.

---

## 8. Verification Matrix & Residual Risks

### 8.1 Multi-Layer Verification Matrix

| Security Property / Component | Unit & KAT Tests | Scenario & Property Tests | Quint Formal Models (`specs/`) | Fuzz Targets (`fuzz/`) |
| --- | --- | --- | --- | --- |
| PQ crypto, transcripts, padding, 2SKD | `dern-core` (`kat.rs`, `crypto.rs`, `recovery.rs`) | `properties.rs` (round-trips, tamper, padding) | — | `parsers` (`SecretKey`, `RecoveryRecord`, unb64) |
| Cert chains, duplicates, root rotation, CRLs | `cert.rs`, `bundle.rs` | `engine/tests.rs`, `properties.rs` | `certs.qnt` (`CASCADE`, duplicate order, `verifyChain`, `RootRotationRecord`, withholding) | `cert`, `bundle` |
| Membership log forks, withholding, rkey races | `membership.rs` | `properties.rs` (subset/order independence) | `membershiplog.qnt` (`seen`, failed rotation, PDS withholding, rkey race) | `view` |
| 4-step key rotation, crash/resume, expiry | `rotation.rs`, `engine/tests.rs` | `engine/tests.rs` (crash/resume, racing writers, expiry) | `membership.qnt` (4-step FSM, crash, racing writes, post-expiry) | `view` |
| Rollback marks, name shadowing, machine guard | `view.rs`, `bundle.rs` | `engine/tests.rs`, `properties.rs` | `rollback.qnt` (multi-item shadowing, offline cache, `ReplayGuard`) | `view`, `bundle` |
| Pairing AEAD, SAS, `expected_did`, chains | `pairing.rs`, `dern-pairing` | `pairing.rs`, `dern-pairing` tests | `pairing.qnt` (`Certifier::Device`, dual `AwaitingApproval`, `expected_did`, auth `Reject`) | `pairing`, `parsers` |
| CUE in-memory overlay, isolation, redaction | `dern-cue`, `dern-cue-bridge` (`bridge_test.go`) | `evaluator.rs` proptests (`cue_string`) | — | `items` |
| Turso column AEAD, v1->v2 migration, Keyring | `dern-store` (`trust.rs`, `keyring.rs`) | Migration/corruption/concurrency tests | — | `store`, `parsers` |
| DID/handle/OAuth/SSRF/DNS anchor/TOTP/env | `dern-atproto`, `env_policy.rs`, `totp.rs` | `dern-atproto` devnet, `scripts/e2e.sh`, `oauth-e2e.mjs` | — | `atproto`, `parsers` |

### 8.2 Known Limitations & Residual Risks

- **Metadata leakage**: PDS operators still observe account DIDs, space membership lists, record counts, ciphertext bucket sizes (up to 64 KiB), and write timestamps.
- **No external audit**: The protocol and custom cryptographic bindings have undergone internal review, formal modeling, property testing, and fuzzing, not a third-party cryptographic audit.
- **Multi-process OAuth refresh**: Concurrent CLI invocations refreshing the same single-use refresh token simultaneously can invalidate the grant, requiring `dern login`.
- **Out-of-band anchor hygiene**: Trust ultimately hinges on users verifying `TrustAnchor` fingerprints (or `_dern.<handle>` DNS anchors under DNSSEC/trusted DoH) before confirming contacts or joining shared vaults.
- **Endpoint compromise**: While unlocked in memory, local OS compromises can inspect process memory or hijack inputs; hardware-backed device signing keys (`Signer`/`Opener` traits) are supported architecturally and planned for future Keystore/TPM bindings.
