package academy.rawkode.dern.data

import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.ReauthScope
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
 * Android design). [title] names the operation in the system prompt, so
 * the user sees what a biometric or screen-lock check authorises.
 *
 * @property rustScope the scope of the Rust re-authentication ticket the
 *   operation will take (WP-C4 adoption).
 * @property clientGated true while Rust does not check this operation's
 *   proof itself (D7, S10): the proof is checked here before the call.
 * @property needsRiskAcknowledgement true when Rust also needs the user to
 *   acknowledge the export's risk (`acknowledgedRisk`).
 */
enum class ReauthenticationScope(
    val title: String,
    val rustScope: ReauthScope,
    val clientGated: Boolean = false,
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
    AddDevice("Add a device", ReauthScope.ADD_DEVICE, clientGated = true),

    /** Deleting a passkey. */
    DeletePasskey("Delete a passkey", ReauthScope.DELETE_PASSKEY, clientGated = true),

    /** A longer idle timeout or a looser background lock. */
    LoosenPolicy("Keep Dern unlocked longer", ReauthScope.LOOSEN_POLICY),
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
     * Has Rust check that [passphrase] opens the keyring of the active
     * account, counted by the wrong-secret limiter, for [scope]. Throws a
     * [DernFailure] when it does not.
     */
    suspend fun provePassphrase(scope: ReauthScope, passphrase: String)
}

/**
 * Turns the user's choice or proof into the [Protection] Rust takes, ported
 * from the Flutter dispatcher's `withNewProtection`, `withUnlockProtection`
 * and `withReauthProtection`:
 * - a device key is unwrapped behind a fresh prompt on every call, never
 *   cached, and its bytes are zeroed when the call returns or throws;
 * - a passphrase becomes a `String` only for the UniFFI call, and its
 *   characters are wiped whatever the result;
 * - a new device key is committed only when the call succeeded, and rolled
 *   back when it threw; the call runs to completion even when its caller is
 *   cancelled, so a cancellation never rolls back a key Rust sealed with.
 */
class ProtectionProvider(
    private val deviceKeys: DeviceKeyVault,
    private val authority: ReauthenticationAuthority,
) {
    /**
     * Runs [block] with a new protection: a staged device key, committed
     * once [block] returns and rolled back if it throws, or the chosen
     * passphrase. With a device key, [block] is not cancellable: it runs to
     * completion even when the caller is cancelled, which then sees the
     * cancellation only after the commit or rollback.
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
                        staged.commit()
                        result
                    } catch (e: Throwable) {
                        staged.rollback()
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
     * How [withReauthentication] will ask: the screen shows a passphrase
     * field only for [ReauthenticationMethod.Passphrase].
     */
    suspend fun reauthenticationMethod(): ReauthenticationMethod =
        chooseReauthenticationMethod(currentUnlockMethod(), deviceKeys.stored, passphraseGiven = false)

    /**
     * Runs [block] with a fresh proof that the user is present, for
     * [scope]: a device key behind a prompt that names the operation, or
     * [passphrase]. Every call asks again. A [ReauthenticationScope.clientGated]
     * scope has Rust check the passphrase before [block] runs, because Rust
     * does not check that operation's proof itself yet.
     */
    suspend fun <T> withReauthentication(
        scope: ReauthenticationScope,
        passphrase: SecretInput?,
        block: suspend (Protection) -> T,
    ): T {
        try {
            val method = chooseReauthenticationMethod(
                currentUnlockMethod(),
                deviceKeys.stored,
                passphraseGiven = passphrase != null && !passphrase.isEmpty,
            )
            return when (method) {
                ReauthenticationMethod.DeviceKey -> {
                    passphrase?.wipe()
                    withDeviceKey(UnlockPurpose.Reauthenticate(scope), block)
                }
                ReauthenticationMethod.Passphrase -> {
                    val text = requirePassphrase(passphrase)
                    if (scope.clientGated) authority.provePassphrase(scope.rustScope, text)
                    block(Protection.Passphrase(text))
                }
            }
        } finally {
            passphrase?.wipe()
        }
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
    }
}
