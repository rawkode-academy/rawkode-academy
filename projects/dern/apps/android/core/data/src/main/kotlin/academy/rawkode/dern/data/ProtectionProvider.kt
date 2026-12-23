package academy.rawkode.dern.data

import academy.rawkode.dern.core.AccountInfo
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.ReauthChallenge
import academy.rawkode.dern.core.ReauthProof
import academy.rawkode.dern.core.ReauthScope
import academy.rawkode.dern.core.ReauthTicket
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext

/** How a new keyring protection is chosen in set-up, pairing, recovery and a protection change. */
sealed interface ProtectionChoice {
    /** A passphrase of at least [MINIMUM_PASSPHRASE_LENGTH] characters, wiped once used. */
    class Passphrase(val secret: SecretInput) : ProtectionChoice {
        override fun toString(): String = "Passphrase($secret)"
    }

    /** A new Keystore device key; [biometricOnly] binds it to the enrolled strong biometrics. */
    data class DeviceKey(val biometricOnly: Boolean) : ProtectionChoice

    companion object {
        /** The shortest new passphrase the app accepts. Rust checks only that it is not empty. */
        const val MINIMUM_PASSPHRASE_LENGTH = 8
    }
}

/**
 * Operations that need a fresh proof that the user is present (§7 of the
 * Android design, S10). Each takes a Rust re-authentication ticket for
 * [rustScope] (WP-C4): Rust checks the proof, so no operation is gated in
 * Kotlin alone. [title] names the operation in the system prompt, so the
 * user sees what a biometric or screen-lock check authorises.
 *
 * @property needsRiskAcknowledgement true when the user must acknowledge
 *   the export's risk first; Rust binds it to the ticket's challenge.
 */
enum class ReauthenticationScope(
    val title: String,
    val rustScope: ReauthScope,
    val needsRiskAcknowledgement: Boolean = false,
) {
    /** A plaintext export of every item. */
    ExportPlaintext("Export passwords", ReauthScope.EXPORT, needsRiskAcknowledgement = true),

    /** A CXF export of passkeys with their private keys. */
    ExportPasskeys("Export passkeys", ReauthScope.EXPORT, needsRiskAcknowledgement = true),

    /** An encrypted `.dern-backup`. */
    ExportBackup("Back up Dern", ReauthScope.EXPORT),

    /** Purging the account's data from the PDS. */
    Purge("Delete all Dern data", ReauthScope.PURGE),

    /** Re-sealing the keyring with a new passphrase or device key. */
    ChangeProtection("Change how Dern unlocks", ReauthScope.CHANGE_PROTECTION),

    /** Sponsoring a new device into the account. */
    AddDevice("Add a device", ReauthScope.ADD_DEVICE),

    /** Granting someone the owner role of a vault or item. */
    GrantOwner("Make someone an owner", ReauthScope.GRANT_OWNER),

    /** Pinning another account's trust anchor. */
    ConfirmAccount("Trust an account", ReauthScope.CONFIRM_ACCOUNT),

    /** Deleting a passkey. */
    DeletePasskey("Delete a passkey", ReauthScope.DELETE_PASSKEY),

    /** A longer idle timeout or a looser background lock. */
    LoosenPolicy("Keep Dern unlocked longer", ReauthScope.LOOSEN_POLICY),

    /** Trusting an app to name the website it shows, for autofill. */
    TrustApp("Trust a browser with every login", ReauthScope.TRUST_APP),
}

/** What a device-key prompt authorises; its text is what the system prompt shows. */
sealed interface UnlockPurpose {
    /** The prompt's title. */
    val title: String

    /** The prompt's subtitle, if any. */
    val subtitle: String?

    /** Opening the keyring. */
    data object Unlock : UnlockPurpose {
        override val title = "Unlock Dern"
        override val subtitle: String? = null
    }

    /** A re-authentication for [scope]. */
    data class Reauthenticate(val scope: ReauthenticationScope) : UnlockPurpose {
        override val title: String
            get() = scope.title
        override val subtitle = "Confirm it is you"
    }
}

/** How the user proves who they are: their passphrase, or a device-key prompt. */
enum class ReauthenticationMethod {
    /** The keyring's passphrase, typed into a secret field. */
    Passphrase,

    /** A biometric or screen-lock prompt that releases the device key. */
    DeviceKey,
}

/**
 * The dispatcher's re-authentication method choice: the keyring's own
 * method when Rust knows it; otherwise the device key only when one is
 * stored and the user gave no passphrase.
 */
fun chooseReauthenticationMethod(
    unlockMethod: UnlockMethod?,
    deviceKeyStored: Boolean,
    passphraseGiven: Boolean,
): ReauthenticationMethod = when (unlockMethod) {
    UnlockMethod.DEVICE_KEY -> ReauthenticationMethod.DeviceKey
    UnlockMethod.PASSPHRASE -> ReauthenticationMethod.Passphrase
    null -> if (deviceKeyStored && !passphraseGiven) {
        ReauthenticationMethod.DeviceKey
    } else {
        ReauthenticationMethod.Passphrase
    }
}

/** What the protection helpers need from Rust. [DernRepository] implements it. */
interface ReauthenticationAuthority {
    /** How the stored keyring is sealed, or `null` when Rust cannot say. */
    suspend fun unlockMethod(): UnlockMethod?

    /**
     * Opens the keyring with [protection]. With [presencePublicKey], Rust
     * also seals it as this device's presence key unless it holds it already
     * (the first unlock after the upgrade, or after the key changed).
     */
    suspend fun unlock(protection: Protection, presencePublicKey: ByteArray? = null): AccountInfo

    /** Asks Rust for a challenge for [scope] on the active account. */
    suspend fun beginReauthentication(scope: ReauthScope, acknowledgedRisk: Boolean): ReauthChallenge

    /** Answers the challenge [nonce] with [proof]; Rust checks it and returns a single-use ticket. */
    suspend fun completeReauthentication(nonce: ByteArray, proof: ReauthProof): ReauthTicket

    /**
     * Whether the keyring's presence key is [publicKey]: `false` when it
     * holds none or another one, whose signatures Rust would refuse.
     */
    suspend fun presenceKeyEnrolled(publicKey: ByteArray): Boolean

    /** Seals [publicKey] as the presence key; [current] must open the keyring. */
    suspend fun enrolPresenceKey(current: Protection, publicKey: ByteArray)

    /** Whether [protection] opens the stored keyring. */
    suspend fun keyringOpensWith(protection: Protection): Boolean
}

/**
 * Turns the user's choice or proof into what Rust takes, ported from the
 * Flutter dispatcher's `withNewProtection`, `withUnlockProtection` and
 * `withReauthProtection`, and moved to Rust re-authentication tickets
 * (WP-C4, A31):
 * - a gated operation gets a single-use ticket Rust issued for its scope,
 *   never the device key or the passphrase;
 * - a device-key user proves presence by a new signature over Rust's
 *   challenge from the auth-bound presence key, behind a prompt that names
 *   the operation; a passphrase user's passphrase is checked by Rust and
 *   counted by its wrong-secret limiter;
 * - a device key is unwrapped behind a fresh prompt on every call, never
 *   cached, and its bytes are zeroed when the call returns or throws; it is
 *   used only to unlock, to seal a new protection and to enrol the presence
 *   key;
 * - a passphrase becomes a `String` only for the UniFFI call, and its
 *   characters are wiped whatever the result;
 * - a new device key is committed only when the call succeeded, and rolled
 *   back when it threw; the call runs to completion even when its caller is
 *   cancelled, so a cancellation never rolls back a key Rust sealed with.
 */
class ProtectionProvider(
    private val deviceKeys: DeviceKeyVault,
    private val presence: PresenceSigner,
    private val authority: ReauthenticationAuthority,
) {
    /**
     * Runs [block] with a new protection: a staged device key, committed
     * once [block] returns and rolled back if it throws, or the chosen
     * passphrase. With a device key, [block] is not cancellable: it runs to
     * completion even when the caller is cancelled, which then sees the
     * cancellation only after the commit or rollback. After a successful
     * [block] with a device key, the presence key for it is enrolled with
     * the new key; a failure there is left to the next unlock or
     * re-authentication, which enrol again.
     */
    suspend fun <T> withNewProtection(choice: ProtectionChoice, block: suspend (Protection) -> T): T =
        when (choice) {
            is ProtectionChoice.Passphrase -> {
                val passphrase = takePassphrase(choice.secret)
                if (passphrase.length < ProtectionChoice.MINIMUM_PASSPHRASE_LENGTH) {
                    throw DernFailure.Failed(SHORT_PASSPHRASE_TEXT)
                }
                block(Protection.Passphrase(passphrase))
            }
            is ProtectionChoice.DeviceKey -> {
                val staged = deviceKey { deviceKeys.create(choice.biometricOnly) }
                // Once Rust may have re-sealed the keyring with the staged key,
                // only the call's own outcome may decide between commit and
                // rollback. A caller cancelled mid-call (a lock clearing the
                // session, the user leaving the screen) would otherwise throw
                // after a successful re-seal and roll back the key the keyring
                // is now sealed with, locking the device out of its keyring.
                withContext(NonCancellable) {
                    try {
                        val result = block(Protection.DeviceKey(staged.key))
                        enrolPresenceKeyQuietly(Protection.DeviceKey(staged.key), choice.biometricOnly)
                        staged.commit()
                        result
                    } catch (e: Throwable) {
                        // The call can fail after the keyring was sealed with
                        // the staged key, in a later step of a set-up. Then
                        // the key stays, or nothing opens the keyring again.
                        if (authority.keyringOpensWith(Protection.DeviceKey(staged.key))) {
                            staged.commit()
                        } else {
                            staged.rollback()
                        }
                        throw e
                    } finally {
                        staged.key.fill(0)
                    }
                }
            }
        }

    /**
     * Runs [block] with the protection that opens the stored keyring: the
     * device key behind an unlock prompt, or [passphrase].
     */
    suspend fun <T> withUnlockProtection(
        method: UnlockMethod,
        passphrase: SecretInput?,
        block: suspend (Protection) -> T,
    ): T = when (method) {
        UnlockMethod.DEVICE_KEY -> {
            passphrase?.wipe()
            withDeviceKey(UnlockPurpose.Unlock, block)
        }
        UnlockMethod.PASSPHRASE -> block(Protection.Passphrase(requirePassphrase(passphrase)))
    }

    /**
     * Unlocks the keyring sealed with [method]. A device-key unlock also
     * enrols this device's presence key with the same prompt, so a keyring
     * sealed before presence keys existed gets one on its first unlock. A
     * presence key the Keystore cannot make never stops the unlock: the next
     * re-authentication enrols one. When [stillWanted] says no once the
     * protection is in hand, the unlock fails with [DernFailure.Locked]
     * before Rust sees it.
     */
    suspend fun unlock(
        method: UnlockMethod,
        passphrase: SecretInput?,
        stillWanted: () -> Boolean = { true },
    ): AccountInfo =
        withUnlockProtection(method, passphrase) { protection ->
            // A lock that landed while the prompt was up wins: the protection
            // never reaches Rust, and the device key is zeroed on the way out.
            if (!stillWanted()) throw DernFailure.Locked()
            val presenceKey = if (method == UnlockMethod.DEVICE_KEY) presencePublicKeyOrNull() else null
            authority.unlock(protection, presenceKey)
        }

    /**
     * How [withReauthentication] will ask: the screen shows a passphrase
     * field only for [ReauthenticationMethod.Passphrase].
     */
    suspend fun reauthenticationMethod(): ReauthenticationMethod =
        chooseReauthenticationMethod(currentUnlockMethod(), deviceKeys.stored, passphraseGiven = false)

    /**
     * Runs [block] with a Rust re-authentication ticket for [scope], made
     * from a fresh proof that the user is present: a presence-key signature
     * behind a prompt that names the operation, or [passphrase]. Every call
     * asks again. [acknowledgedRisk] is the user's acknowledgement of an
     * export's risk, which Rust binds to the ticket; a scope that needs it
     * is refused without it, before anything is asked. The ticket is good
     * once, for 60 seconds and until the next lock; its bytes are zeroed
     * when [block] returns or throws.
     */
    suspend fun <T> withReauthentication(
        scope: ReauthenticationScope,
        passphrase: SecretInput?,
        acknowledgedRisk: Boolean = false,
        block: suspend (ReauthTicket) -> T,
    ): T {
        try {
            if (scope.needsRiskAcknowledgement && !acknowledgedRisk) {
                throw DernFailure.Failed(RISK_TEXT)
            }
            val acknowledged = scope.needsRiskAcknowledgement && acknowledgedRisk
            val method = chooseReauthenticationMethod(
                currentUnlockMethod(),
                deviceKeys.stored,
                passphraseGiven = passphrase != null && !passphrase.isEmpty,
            )
            val ticket = when (method) {
                ReauthenticationMethod.DeviceKey -> {
                    passphrase?.wipe()
                    presenceTicket(scope, acknowledged)
                }
                ReauthenticationMethod.Passphrase -> {
                    val text = requirePassphrase(passphrase)
                    val challenge = authority.beginReauthentication(scope.rustScope, acknowledged)
                    authority.completeReauthentication(challenge.nonce, ReauthProof.Passphrase(text))
                }
            }
            try {
                return block(ticket)
            } finally {
                ticket.id.fill(0)
            }
        } finally {
            passphrase?.wipe()
        }
    }

    /**
     * A ticket for [scope] from a presence-key signature over Rust's
     * challenge. The key is enrolled first unless the keyring holds exactly
     * this Keystore key, behind a device-key prompt (enrolling needs the
     * unlock secret): the keyring may hold none, or an older key after an
     * enrolment that failed once the Keystore had replaced it. A key the
     * platform invalidated is enrolled again once, then signs a new
     * challenge.
     */
    private suspend fun presenceTicket(scope: ReauthenticationScope, acknowledgedRisk: Boolean): ReauthTicket {
        val biometricOnly = deviceKeys.biometricOnly
        val purpose = UnlockPurpose.Reauthenticate(scope)
        val key = deviceKey { presence.publicKey(biometricOnly) }
        if (key.created || !authority.presenceKeyEnrolled(key.encoded)) enrolPresenceKey(purpose, key.encoded)
        val signed = try {
            signChallenge(scope, acknowledgedRisk, biometricOnly)
        } catch (_: PresenceKeyInvalidated) {
            val replacement = deviceKey { presence.publicKey(biometricOnly) }
            enrolPresenceKey(purpose, replacement.encoded)
            signChallenge(scope, acknowledgedRisk, biometricOnly)
        }
        val (challenge, signature) = signed
        try {
            return authority.completeReauthentication(challenge.nonce, ReauthProof.PresenceSignature(signature))
        } finally {
            signature.fill(0)
        }
    }

    /** A new challenge for [scope] and the presence key's signature over exactly its signed message. */
    private suspend fun signChallenge(
        scope: ReauthenticationScope,
        acknowledgedRisk: Boolean,
        biometricOnly: Boolean,
    ): Pair<ReauthChallenge, ByteArray> {
        val challenge = authority.beginReauthentication(scope.rustScope, acknowledgedRisk)
        val signature = deviceKey {
            presence.sign(biometricOnly, UnlockPurpose.Reauthenticate(scope), challenge.signedMessage)
        }
        return challenge to signature
    }

    /** Seals [publicKey] as the presence key with the device key, behind a prompt for [purpose]. */
    private suspend fun enrolPresenceKey(purpose: UnlockPurpose, publicKey: ByteArray) {
        withDeviceKey(purpose) { protection -> authority.enrolPresenceKey(protection, publicKey) }
    }

    /** Enrols the presence key with a new device key [protection]; failures are left for later. */
    private suspend fun enrolPresenceKeyQuietly(protection: Protection.DeviceKey, biometricOnly: Boolean) {
        try {
            authority.enrolPresenceKey(protection, presence.publicKey(biometricOnly).encoded)
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            // The next unlock or re-authentication enrols it.
        }
    }

    /** The presence key for the stored device key, or `null` when the Keystore cannot make one. */
    private suspend fun presencePublicKeyOrNull(): ByteArray? = try {
        presence.publicKey(deviceKeys.biometricOnly).encoded
    } catch (e: CancellationException) {
        throw e
    } catch (_: Exception) {
        null
    }

    private suspend fun currentUnlockMethod(): UnlockMethod? = try {
        authority.unlockMethod()
    } catch (e: CancellationException) {
        throw e
    } catch (_: Exception) {
        null
    }

    private suspend fun <T> withDeviceKey(purpose: UnlockPurpose, block: suspend (Protection) -> T): T {
        val key = deviceKey { deviceKeys.unwrap(purpose) }
        try {
            return block(Protection.DeviceKey(key))
        } finally {
            key.fill(0)
        }
    }

    /** The passphrase as the `String` UniFFI takes; the characters are wiped. Refuses an empty one. */
    private fun requirePassphrase(secret: SecretInput?): String {
        if (secret == null || secret.isEmpty) {
            secret?.wipe()
            // Never sent to Rust: an empty passphrase would only spend an attempt.
            throw DernFailure.Failed(EMPTY_PASSPHRASE_TEXT)
        }
        return takePassphrase(secret)
    }

    private fun takePassphrase(secret: SecretInput): String = secret.use { String(it) }

    /** Runs a Keystore operation, turning its failures into user-safe text. */
    private suspend fun <T> deviceKey(operation: suspend () -> T): T = try {
        operation()
    } catch (e: CancellationException) {
        throw e
    } catch (e: DernFailure) {
        throw e
    } catch (e: PresenceKeyInvalidated) {
        throw e
    } catch (e: IllegalStateException) {
        // The Keystore wrapper's own messages and the system prompt's error
        // text are written for users.
        throw DernFailure.Failed(e.message?.let(::capped) ?: DEVICE_KEY_TEXT)
    } catch (_: Exception) {
        throw DernFailure.Failed(DEVICE_KEY_TEXT)
    }

    private companion object {
        const val EMPTY_PASSPHRASE_TEXT = "Enter your passphrase."
        const val SHORT_PASSPHRASE_TEXT = "Use a passphrase of at least 8 characters."
        const val DEVICE_KEY_TEXT = "This device could not confirm it is you. Try again."
        const val RISK_TEXT = "Confirm that you understand the risk of this export first."
    }
}
