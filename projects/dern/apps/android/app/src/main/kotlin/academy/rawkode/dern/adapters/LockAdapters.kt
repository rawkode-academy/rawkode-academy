package academy.rawkode.dern.adapters

import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.DeviceKeyVault
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.ProtectionProvider
import academy.rawkode.dern.data.ReauthenticationAuthority
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.data.chooseReauthenticationMethod
import academy.rawkode.dern.feature.lock.UnlockSource
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.CancellationException

/**
 * The lock screen's [UnlockSource] over [ProtectionProvider]: a device-key
 * unlock shows a fresh system prompt and zeroes the key afterwards, a
 * passphrase is checked and counted by Rust's wrong-secret limiter and
 * wiped, and a successful unlock runs the repository's post-unlock hooks.
 *
 * The method is the keyring's own when Rust names it; otherwise the device
 * key only when one is stored, as the Flutter dispatcher chose.
 *
 * A lock wins over an unlock in flight: when [lock]'s epoch moves while
 * the prompt is up, the protection never reaches Rust, and when it moves
 * while Rust unlocks, Rust is asked to lock again. Either way the lock
 * screen stays and the unlock fails with [DernFailure.Locked].
 */
class ProtectionUnlockSource(
    private val authority: ReauthenticationAuthority,
    private val deviceKeys: DeviceKeyVault,
    private val protection: ProtectionProvider,
    private val lock: LockController,
) : UnlockSource {
    override suspend fun unlockMethod(): UnlockMethod {
        val stored = try {
            authority.unlockMethod()
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            null
        }
        return when (chooseReauthenticationMethod(stored, deviceKeys.stored, passphraseGiven = false)) {
            ReauthenticationMethod.DeviceKey -> UnlockMethod.DEVICE_KEY
            ReauthenticationMethod.Passphrase -> UnlockMethod.PASSPHRASE
        }
    }

    override suspend fun unlock(method: UnlockMethod, passphrase: SecretInput?) {
        val epoch = lock.lockEpoch.value
        protection.unlock(method, passphrase, stillWanted = { lock.lockEpoch.value == epoch })
        if (lock.lockEpoch.value != epoch) {
            lock.lockNow(LockReason.EXPLICIT)
            throw DernFailure.Locked()
        }
    }
}
