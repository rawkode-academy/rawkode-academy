# Passkey recovery

Use synthetic data only. No provider has been verified on physical hardware.
There has been no independent audit. Local device unlock and encrypted
backup passwords are separate from account recovery.

Mobile setup defaults to one passkey. Saving and verifying it are separate
steps. Use the same provider for both. Verification must return a valid
assertion and a 32-byte PRF result for the credential just saved. Enrolling
a backup is optional. If enabled, repeat both steps with an independent
provider or compatible security key. Either credential can recover the account.

On Android, note the short label shown when saving (for example, `Dern 4wZjV2ka`).
Dern requests the newly saved ID first. If Android cannot find it or returns a
different ID, wait for that label to appear and choose **Retry** for the same ID
or **Browse** to select it from the provider. Both keep the original registration
in memory and reject any other credential. Cancel or leave the dialog idle for
two minutes to stop the pending verification.
A saved entry alone does not confirm that account setup completed.

The Android app expects an `android:apk-key-hash:` origin bound to the reviewed
Play app signing certificate. Android must report that certificate as the
single active signer or a verified ancestor of the single active signer.
When the pinned signer is current, Dern also recognizes the original signer
at the start of the Android-verified rotation history. Android's older
[PackageInfo.signatures API](https://developer.android.com/reference/android/content/pm/PackageInfo#signatures)
reports that identity after rotation. The history must end at the pinned key.
Intermediate signers receive no such exception. A different active key does
not become trusted for assertions through rotation. Both expected origins
come from local configuration and OS data before the passkey prompt.
Review the Play signing certificate against the cuenv domain configuration
before changing the pin. Never copy an origin from a failed assertion into
the trust list. The verifier accepts padded or unpadded Base64 and
Base64url only for the same 32-byte digest. It verifies the signature over
the original client data. A successful Digital Asset Links check does not
make the website an acceptable substitute for the native app origin.
When reporting an origin mismatch, share only the error category and build
number. Keep the raw assertion and client data private.

## Client requirements

- The bundled RP ID is `dern.rawkode.academy`. Validate the production
  domain, Apple associated domains and Android signing associations
  before release. Native adapters target Apple AuthenticationServices
  (iOS 18+) and Android Credential Manager. Verify PRF support for each
  OS, provider and device combination. Browser support is unverified.
- The CLI and desktop use a local USB CTAP2 adapter. Install python-fido2
  2.x for `/usr/bin/python3` or build with `DERN_FIDO_PYTHON` pointing to
  an absolute, trusted interpreter with that package. The isolated helper
  handles sensitive PRF bytes. Connect one key at a time. Use built-in
  verification for GUI use without a private terminal for PIN entry.
- Use `dern init --credentials 2` for two hardware keys. Desktop setup
  enrols one. Save the public output of `dern anchor` independently.
  Use `dern recover --expected-anchor 'DID#fingerprint'` with the actual
  saved value on a fresh installation. Omitting it trusts the first
  valid account view that the credential opens.
- Use `dern device rotate-root --credentials 2` to replace the whole
  recovery set. Verify a current credential and enrol replacements.
  Record the new anchor independently. Revoke compromised devices too.
  Ask the owner of each shared vault Dern lists to rotate its key: the old
  account key opens it until then.

## Managing recovery passkeys

On an enrolled full device open **Devices → Manage recovery passkeys**.
In the native iOS app use **Account and Devices**. Update your recovery
clients first. Older clients only see the initial set for a signing root
and cannot recover with a passkey added later to that root.

- **Test passkey** asks you to select a credential. A check mark identifies
  the matching entry after the credential opens its encrypted account keys.
  The short label is local to Dern and may differ from your provider's label.
  This test does not add a device or test syncing to a new device.
- **Add passkey** verifies one current credential, then saves and verifies
  a new one. All existing credentials keep working. Each of the up to eight
  credentials can independently recover the account. Prefer a separate
  provider or security key. Test it on another device.
- **Replace** retires the selected entry. Verify every passkey you are
  keeping, once each, in any order. When replacing your only credential,
  verify that one first. Save and verify the replacement.
- **Remove** also requires every remaining passkey. You cannot remove the
  last one. Use **Replace all** if you have one working credential but
  cannot verify the others and want to start a new set.

Replacement and removal rotate account and owned vault keys. They require
authority over all known vaults and cannot run in Travel Mode. Save the new
fingerprint independently. A retired credential can still open old copies.
Revoke lost devices separately. Removing an entry from Dern leaves the
credential with its provider.

Make one change at a time. If verification fails, the app closes or the
connection drops, keep all credentials. Reload the set, test the passkeys
and check vault access before retrying. A saved passkey can exist without
a confirmed enrolment. A rotation may have finished for only some vaults.

## What the PDS can see

Treat the personal data server (PDS) as hostile. It can copy records and
blobs, count recovery credentials, observe activity, withhold records and
serve an old view. The recovery record contains scoped credential handles,
public keys, nonces, encrypted account seeds and a signature. Device
certificates issued during setup, recovery and pairing use the label "Device". Public keys and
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

- Verify the platform requirements above and make interrupted account
  publication and multi-vault rotation safely resumable. A malicious
  host can keep previous envelopes. Old keys may still open historical
  data, and a split view can hide rotation from another device.
- Verify account roots and membership freshness independently of the PDS.
  Online checks block offline fallback on sensitive writes, but a host can
  still hide updates. A fresh device lacks earlier local pins.
- Extend the synthetic restore test to an isolated installed client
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
