# Dern threat model

This is the short, reviewable statement of what Dern protects, from whom, and
what it does not try to stop. The cryptographic detail behind each claim is in
[docs/security-design.md](docs/security-design.md); the protocol models are in
[specs/](specs/README.md). Report a way to break any claim here through
[SECURITY.md](SECURITY.md).

Status: draft for outside review
([rawkode/dern#28](https://github.com/rawkode/dern/issues/28)). Dern has not
had an external audit.

## What Dern protects

| Asset | Where it lives | Goal |
| --- | --- | --- |
| Item contents (passwords, TOTP seeds, keys, notes, attachments) | Encrypted records and blobs on PDSes; decrypted only on unlocked devices | Confidentiality and integrity against everyone outside the vault |
| Vault keys (one per epoch) | Wrapped to each member device in envelope records | Only current members' devices can unwrap the current epoch |
| Account root key | Offline recovery kit, or WebAuthn PRF passkeys | Only the account holder can certify devices and rotate the root |
| Device keys | Local keyring, sealed by a passphrase or hardware (Keystore, Secure Enclave, OS keychain, FIDO2) | Unusable from a copied disk or backup |
| Vault membership | Signed membership log in the vault space | Only the vault's authority changes who is a member |
| Who can see what (metadata) | PDS (identity, vault and contact spaces) | Kept to what [Accepted risks](#accepted-risks) lists |

## Who might attack, and what they can do

| Actor | Assumed power | What Dern still guarantees |
| --- | --- | --- |
| **A PDS or network operator** (including a future quantum adversary recording traffic) | Reads every record and blob; drops, delays, replays, reorders or forges records; serves different views to different readers; breaks classical atproto auth and TLS | Cannot read items or forge a record any Dern client accepts. Cannot roll an item or the membership log back below what a device has seen. Cannot keep a removed member's key in use once a reader sees the removal. Can deny service. |
| **A former vault member** | Kept every key they ever held | Cannot read anything written after the rotation that removed them. Can read what they could read before. |
| **A current vault member** (reader, writer or co-owner) | Holds the current epoch key and a valid device | A reader cannot write. A writer cannot change membership, inject code through item types or environment values, or hide an edit by another member. Only the authority signs membership changes. |
| **A web page** | Runs any script in its own origin and frames | Cannot read Dern's storage, click Dern's UI for the user, or get a login for another origin. Runs no Dern code at all unless the user opted in to all-site autofill. |
| **Another app or user on the same machine** | Runs as a different OS user, or as an unprivileged app | Cannot reach the agent socket (same-UID check), the keyring (0600, sealed) or the clipboard after expiry. Copies made in the browser extension expire too: the agent makes them. |
| **Someone with the device while it is locked** (theft, seizure, border search) | Has the disk and backups | Cannot open the keyring without the passphrase or hardware key. Travel Mode removes chosen vaults from the device. |
| **A pairing eavesdropper** | Sees or relays the pairing ticket and mailbox | Cannot join unless both screens show the same code and the user confirms it. |
| **A malicious import file or vault config** | Crafted 1Password, Bitwarden, KeePass, CSV or CUE input | Bounded memory and time; no disk or network access during evaluation. |

## Trust boundaries

1. **The unlocked device is trusted.** Its OS, memory, clock and the user's
   eyes form the trusted computing base. Everything else, including every
   byte a PDS returns, is checked before use (`view::build`).
2. **The root key is the anchor of an account.** Contacts trust it on first
   use only after comparing its fingerprint out of band. Root, device and
   revocation records live in a private identity space that only the
   account's own devices and the accounts it shares a vault or contact with
   can read, and a signed head chain stops a host hiding a revocation or
   rolling the identity back.
3. **The vault authority is the anchor of a vault.** Membership changes must
   chain to the authority's signature.
4. **The browser extension trusts `dern-agent`, not the page.** The extension
   holds no secrets; every request goes to the agent over an X-Wing channel
   confirmed by a six-digit code.
5. **An Android app names its website only if Dern knows it as a browser.**
   Dern has the common browsers built in, each by package name and signing
   certificate. The user can add others, one at a time, on one phone
   (accepted risk below). Any other app is only itself, whatever page it
   says it shows.

## Non-goals

- Protecting secrets on a device that is compromised while unlocked (malware,
  a hostile OS, a keylogger, a shoulder-surfer).
- Hiding from a PDS that the account uses Dern, how many vaults it has, who
  is in them, how big items are or when they change.
- Revoking what a removed member already read.
- Availability. A PDS or network can always refuse to serve.
- Recovering an account whose recovery kit, passkeys and every device are
  all lost.

## Accepted risks

- **Metadata:** PDS operators see DIDs, space membership, record counts,
  padded sizes (up to 256 KiB) and write times. The public repo holds no
  Dern records; anyone the account shares a vault or contact with can read
  its identity space.
- **Trust on first use:** a user who confirms a contact without comparing the
  fingerprint can be given the wrong key.
- **Classical atproto auth:** OAuth sessions, space credentials and repo
  signatures are classical. Dern does not rely on them for confidentiality or
  integrity, only to reach the PDS.
- **Same-account races:** two devices of one account writing the same item at
  once both keep their versions in history; the later one wins.
- **Edits during a key rotation:** an item saved in the moment between a
  rotation's last sync and its new membership entry is under the old key.
  The writer's client notices and saves it again under the new key; if that
  client stopped first, the next of the writer's or the vault owner's devices
  to open the vault does it. If someone edited the item in between, that edit
  stands, the other stays in history, and Dern says so.
- **Hidden items:** a host can withhold records. A device that has seen an
  item keeps its copy, warns that the server no longer returns it, and
  carries it through a key rotation. A device that has never seen the item,
  or no longer has the copy, cannot know what it says; the second still warns.
- **A browser the user chose to trust:** Android autofill believes such an app
  about the website it shows, so a dishonest or compromised one can claim any
  website and be offered, and filled with, the login saved for it. Dern says
  so before it adds the app, and asks the user to prove who they are. It ties
  the choice to the one signing certificate the app had at that moment, so
  another app with the same name, or an update signed by someone else, is not
  trusted. The choice is sealed in that phone's keyring and never syncs: no
  other device, vault member or server can add one. It stops counting as soon
  as it is removed, which needs no proof, but a login already filled stays
  with the app. It never lets an app use a passkey for a website.
- **No external audit yet** ([rawkode/dern#29](https://github.com/rawkode/dern/issues/29)),
  and the post-quantum crates are pre-1.0 (pinned, with known-answer tests).

## How the claims are checked

| Layer | Where |
| --- | --- |
| Scenario tests against a malicious network | `crates/dern-core/src/engine/tests.rs` |
| Property tests | `crates/dern-core/tests/properties.rs` |
| Known-answer tests for the post-quantum primitives | `crates/dern-core/tests/kat.rs` |
| Protocol models, each with an attacker and a must-fail check | `specs/*.qnt`, `scripts/quint.sh` |
| Fuzzing of every parser | `fuzz/`, `scripts/fuzz.sh` |
| Client protections, one row per protection | [docs/client-conformance.md](docs/client-conformance.md) |
| Open weaknesses | [Security issues in rawkode/dern](https://github.com/rawkode/dern/issues?q=is%3Aopen+label%3Asecurity) |

## Changing this document

Update it in the same pull request as any change to the trust model, a
non-goal or an accepted risk, and update the README's status note if a
guarantee is weakened.
