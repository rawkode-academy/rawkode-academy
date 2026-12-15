package academy.rawkode.dern.data

import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.ReauthTicket
import academy.rawkode.dern.security.SecretInput

/** Where the keyring is re-sealed: Rust. [DernRepository] implements it. */
interface KeyringProtectionStore {
    /**
     * Re-seals the keyring with [protection], authorised by
     * [reauthentication], a `CHANGE_PROTECTION` ticket Rust redeems. A
     * keyring that moves to a passphrase leaves no Keystore key behind.
     */
    suspend fun changeProtection(reauthentication: ReauthTicket, protection: Protection)
}

/**
 * Changing how the keyring unlocks (§7 of the Android design): from a
 * passphrase to the device key, the other way, or to a new passphrase or
 * device key.
 *
 * The user first proves who they are with the protection the keyring has
 * now: Rust issues a `CHANGE_PROTECTION` ticket only for the current
 * passphrase or a fresh presence-key signature behind a prompt. Only then
 * is the new protection made (a new device key is staged and committed
 * only once Rust re-sealed with it), and the stored Keystore key is
 * deleted when the keyring moves to a passphrase. Every passphrase is
 * wiped whatever happens.
 */
class KeyringProtection(
    private val protection: ProtectionProvider,
    private val store: KeyringProtectionStore,
) {
    /**
     * Re-seals the keyring with [choice]. [currentPassphrase] proves the
     * user when the keyring is sealed with a passphrase; a device-key
     * keyring asks the system prompt instead. A new passphrase shorter
     * than [ProtectionChoice.MINIMUM_PASSPHRASE_LENGTH] is refused before
     * anything is asked, so no proof is spent on it.
     */
    suspend fun change(currentPassphrase: SecretInput?, choice: ProtectionChoice) {
        val newPassphrase = (choice as? ProtectionChoice.Passphrase)?.secret
        try {
            if (newPassphrase != null && newPassphrase.length < ProtectionChoice.MINIMUM_PASSPHRASE_LENGTH) {
                currentPassphrase?.wipe()
                throw DernFailure.Failed(SHORT_PASSPHRASE_TEXT)
            }
            protection.withReauthentication(ReauthenticationScope.ChangeProtection, currentPassphrase) { ticket ->
                protection.withNewProtection(choice) { sealed -> store.changeProtection(ticket, sealed) }
            }
        } finally {
            currentPassphrase?.wipe()
            newPassphrase?.wipe()
        }
    }

    private companion object {
        const val SHORT_PASSPHRASE_TEXT = "Use a passphrase of at least 8 characters."
    }
}
