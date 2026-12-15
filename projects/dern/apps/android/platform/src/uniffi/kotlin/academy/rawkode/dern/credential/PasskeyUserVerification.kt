package academy.rawkode.dern.credential

import androidx.fragment.app.FragmentActivity
import academy.rawkode.dern.AndroidKeystoreWrapper
import academy.rawkode.dern.AndroidPresenceKey
import academy.rawkode.dern.PresenceKeyInvalidatedException
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.keyringDir
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * How a passkey ceremony proves user verification (S14).
 *
 * [Presence] is the proof Rust checks: the enrolled presence key's
 * signature, behind a fresh prompt, over exactly the message Rust names
 * for the ceremony. [Unproven] is the platform prompt's result, which Rust
 * has to take on the client's word; it is used only when the keyring holds
 * no presence key of this device (the Flutter app never enrols one), and
 * goes with that app.
 */
internal sealed interface UserVerification {
    class Presence(val signature: ByteArray) : UserVerification

    data class Unproven(val verified: Boolean) : UserVerification
}

/**
 * Signs [message] with this device's presence key after a fresh prompt
 * titled [title], when the keyring holds that key; otherwise runs the
 * platform's CryptoObject check. Returns `null` when neither can run
 * (no screen lock).
 */
internal suspend fun verifyPasskeyUser(
    activity: FragmentActivity,
    client: DernClient,
    message: ByteArray,
    title: String,
    subtitle: String?,
): UserVerification? {
    val keys = AndroidKeystoreWrapper(activity, keyringDir(activity))
    if (!keys.available) return null
    val mode = AndroidPresenceKey.mode(
        activity,
        AndroidKeystoreWrapper.isStoredBiometricOnly(keyringDir(activity)),
    )
    val publicKey = withContext(Dispatchers.IO) { AndroidPresenceKey.existingPublicKey(mode) }
    val enrolled = publicKey != null && runCatching { client.presenceKeyEnrolledIs(publicKey) }.getOrDefault(false)
    if (enrolled) {
        try {
            return UserVerification.Presence(AndroidPresenceKey(activity).sign(mode, message, title, subtitle))
        } catch (_: PresenceKeyInvalidatedException) {
            // The platform dropped the key; the app enrols a new one on its
            // next unlock. Until then the prompt below is all there is.
        }
    }
    return UserVerification.Unproven(keys.verifyUserWithCrypto(title = title, subtitle = subtitle))
}
