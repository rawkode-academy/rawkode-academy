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
 * no presence key at all (the Flutter app never enrols one), and goes with
 * that app. Rust refuses an unproven `userVerified = true` once a presence
 * key is enrolled.
 */
internal sealed interface UserVerification {
    class Presence(val signature: ByteArray) : UserVerification

    data class Unproven(val verified: Boolean) : UserVerification
}

/**
 * Signs [message] with this device's presence key after a fresh prompt
 * titled [title], when the keyring holds a presence key; otherwise runs the
 * platform's CryptoObject check. Returns `null` when neither can run
 * (no screen lock).
 *
 * Fails closed: an enrolment check Rust could not answer is thrown, never
 * read as "no key", and a keyring with a presence key that this device's
 * key does not match, or that the platform invalidated, throws
 * [PresenceKeyInvalidatedException] rather than falling back to the
 * unproven prompt. The app enrols a new key on its next unlock.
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
    if (!client.presenceKeyEnrolled()) {
        return UserVerification.Unproven(keys.verifyUserWithCrypto(title = title, subtitle = subtitle))
    }
    val mode = AndroidPresenceKey.mode(
        activity,
        AndroidKeystoreWrapper.isStoredBiometricOnly(keyringDir(activity)),
    )
    val publicKey = withContext(Dispatchers.IO) { AndroidPresenceKey.existingPublicKey(mode) }
    if (publicKey == null || !client.presenceKeyEnrolledIs(publicKey)) {
        throw PresenceKeyInvalidatedException(PRESENCE_KEY_CHANGED_TEXT)
    }
    return UserVerification.Presence(AndroidPresenceKey(activity).sign(mode, message, title, subtitle))
}

private const val PRESENCE_KEY_CHANGED_TEXT =
    "This device's verification key changed. Open Dern and unlock it to set it up again, then try again."
