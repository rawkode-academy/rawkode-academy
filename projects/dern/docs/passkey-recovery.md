# Passkey recovery prototype

Keep real vaults out of this build. The Rust engine and mobile callback
interface implement initial enrolment and recovery. The CLI and app setup
screens still use the older account flow. No provider has been verified on
a physical device. There has been no independent audit.

## What the PDS can see

Treat the personal data server (PDS) as hostile. It can copy records and
blobs, count recovery credentials, observe activity, withhold records and
serve an old view. The recovery record contains scoped credential handles,
public keys, nonces, encrypted account seeds and a signature. Device
certificates issued by this path use the label "Device". Public keys and
timestamps can still link activity.

A copy of those records alone should be insufficient to decrypt the vault.
Anyone who obtains a usable credential and can satisfy user verification
may be able to recover the account. This includes someone who compromises
a sync provider account sufficiently to restore and use that credential.
An unlocked endpoint or malicious client can also expose plaintext.

## How recovery works

1. Obtain the account DID through the authenticated transport. Bundle a
   stable relying party ID and exact trusted origin in the client. Never
   accept either setting from the PDS. Authenticate the native app's domain
   association before enabling the platform adapter.
2. Create a discoverable credential with a distinct random user handle.
   Immediately request an assertion for that credential with required user
   verification, a fresh challenge and the PRF input derived from DID and
   relying party ID. Repeat for each independent provider or key.
3. Check the signed assertion, challenge, origin, RP hash, presence and
   verification flags. Require a local 32-byte PRF result. The assertion
   signature does not authenticate the PRF result. The local credential
   manager and its bridge are trusted. Never log or upload extension
   output, account seeds or derived keys.
4. Derive a separate wrapping key for each credential. Bind its
   XChaCha20-Poly1305 envelope to the account scope, credential handle and
   account signing root. Sign the whole ordered set with the account root.
   Each envelope opens the same account keys. Vault encryption is unchanged.
5. On a fresh device, sign in to the PDS and request one discoverable
   credential with the same PRF input and a new challenge. Verify the set
   and assertion, open one envelope and check the recovered account keys
   against the published identity before enrolling the device. Missing PRF
   support or failure to authenticate stops this path.

One to eight credentials can be enrolled at creation. Prefer two and test
each on a second device before trusting either. For example, use a synced
passkey and a PRF-capable hardware key kept separately. Two IDs cannot
prove provider independence. Synced copies may disappear together. Losing
all usable credentials and devices can permanently lock you out.

## Release blockers

- Implement and test native and CLI adapters, select a stable production
  domain, validate app associations and remove the older account and
  recovery paths across clients. Keep local device protection separate.
  Make setup resumable if publishing the account succeeds and writing the
  recovery record or saving the local keyring fails.
- Support authenticated replacement and removal with a verified surviving
  credential. Deleting a slot cannot revoke an envelope a hostile host
  retained. Rotate compromised account and vault keys, reissue grants and
  protect future writes with independently witnessed current state.
  Previously copied plaintext or decryptable history cannot be recalled.
- Verify account roots and membership freshness independently of the PDS.
  Online checks block offline fallback on sensitive writes, but a host can
  still hide updates. A fresh device lacks earlier local pins.
- Restore a complete encrypted backup on an isolated new installation
  without the original PDS. Compare vault boundaries, history, attachments,
  passkeys and unsupported fields. Imports can partially succeed.
- Audit endpoints, release artefacts and cryptography independently before
  accepting production secrets.

## Evidence required

Rust tests use software ES256 assertions with synthetic PRF results and
an in-memory server. They cover independent recovery, replay, wrong PRF
output and alteration of the signed set. They cannot establish sync or
hardware compatibility.

The synthetic 1Password integration test imports 19 items across two
vaults, creates an encrypted backup, drops the source engine and network,
then restores to an empty in-memory server with a different account. It
checks item, attachment and passkey counts, password history, document
bytes and a signature verified with the original imported public key.
This covers passkeys stored as vault items. The separate account recovery
credentials stay with their authenticators. The fixture cannot establish
lossless restore for every 1Password export.

Test Apple and Google separately after a fresh-device restore. Test a
second provider and a physical security key with the first provider
unavailable. Repeat over each supported browser, native and CLI transport.
Record OS, client, authenticator and provider versions, cancellation,
unsupported PRF, missing user verification, and the outcome after deleting
the original device. Never record secrets or raw assertion payloads.
