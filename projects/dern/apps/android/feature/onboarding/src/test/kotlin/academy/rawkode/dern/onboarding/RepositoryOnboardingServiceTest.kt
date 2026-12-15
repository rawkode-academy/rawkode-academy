package academy.rawkode.dern.onboarding

import academy.rawkode.dern.core.DernBackupHeaderInfo
import academy.rawkode.dern.core.DernClientInterface
import academy.rawkode.dern.core.QrMatrix as RustQrMatrix
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.core.SessionPolicyLimits
import academy.rawkode.dern.core.TotpCode
import academy.rawkode.dern.data.DernFunctions
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.data.DeviceKeyVault
import academy.rawkode.dern.data.PendingApprovals
import academy.rawkode.dern.data.PresencePublicKey
import academy.rawkode.dern.data.PresenceSigner
import academy.rawkode.dern.data.ProtectionProvider
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.data.SignInLauncher
import academy.rawkode.dern.data.StagedDeviceKey
import academy.rawkode.dern.data.SyncScheduler
import academy.rawkode.dern.data.UnlockPurpose
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.lang.reflect.Proxy

/** The real onboarding service over the repository, with the platform faked. */
class RepositoryOnboardingServiceTest {
    private class RecordingClipboard : SensitiveClipboard {
        val secrets = mutableListOf<Pair<SecretCopyKind, String>>()
        val publics = mutableListOf<String>()
        override val expiry: StateFlow<Long?> = MutableStateFlow(null)
        override suspend fun copyField(vault: String, item: String, field: String) = error("not a field")
        override suspend fun copySecret(kind: SecretCopyKind, value: String) {
            secrets += kind to value
        }
        override suspend fun copyPublic(value: String) {
            publics += value
        }
        override suspend fun clearNow() {}
        override suspend fun refresh() {}
    }

    private class Vault(
        override val available: Boolean,
        override val strongBiometricAvailable: Boolean,
    ) : DeviceKeyVault {
        override val stored = false
        override val biometricOnly = false
        override suspend fun create(biometricOnly: Boolean): StagedDeviceKey = error("no prompt in this test")
        override suspend fun unwrap(purpose: UnlockPurpose): ByteArray = error("no prompt in this test")
        override fun deleteStoredKey() {}
    }

    private object NoPresence : PresenceSigner {
        override suspend fun publicKey(biometricOnly: Boolean): PresencePublicKey = error("no presence key")
        override suspend fun sign(biometricOnly: Boolean, purpose: UnlockPurpose, message: ByteArray): ByteArray =
            error("no presence key")
    }

    /** The bindings' free functions; only the QR encoder answers. */
    private class QrFunctions : DernFunctions {
        val encoded = mutableListOf<String>()
        override fun totpNow(totp: String): TotpCode = error("unused")
        override fun validateTotpSecret(totp: String): String = error("unused")
        override fun isSecretField(kind: String, key: String): Boolean = error("unused")
        override fun inspectDernBackup(backupBytes: ByteArray): DernBackupHeaderInfo = error("unused")
        override fun sessionPolicyLimits(): SessionPolicyLimits = error("unused")
        override fun sensitiveClipboardTtlSeconds(): ULong = error("unused")
        override fun qrMatrix(text: String): RustQrMatrix {
            encoded += text
            return RustQrMatrix(2u, listOf(true, false, false, true))
        }
    }

    private val lock = FakeLockController()

    /** A client whose every method fails: these tests make no client call. */
    private val unusedClient = Proxy.newProxyInstance(
        DernClientInterface::class.java.classLoader,
        arrayOf(DernClientInterface::class.java),
    ) { _, method, _ -> error("unexpected client call ${method.name}") } as DernClientInterface
    private val clipboard = RecordingClipboard()
    private val functions = QrFunctions()

    private fun service(vault: Vault = Vault(available = true, strongBiometricAvailable = true)): RepositoryOnboardingService {
        val repository = DernRepository(
            handle = { unusedClient },
            lock = lock,
            autofillCaches = {},
            sync = object : SyncScheduler {
                override val syncChanges = emptyFlow<Unit>()
                override fun scheduleSync() {}
            },
            deviceKeys = vault,
            signIn = object : SignInLauncher {
                override fun open(url: String) {}
                override fun signInEnded() {}
            },
            recovery = { error("no ceremony") },
            approvals = PendingApprovals(lock),
            functions = functions,
            io = Dispatchers.Unconfined,
        )
        return RepositoryOnboardingService(
            repository = repository,
            protection = ProtectionProvider(vault, NoPresence, repository),
            deviceKeys = vault,
            deviceName = { "Pixel 9" },
            clipboard = clipboard,
            lock = lock,
        )
    }

    @Test
    fun pairingTicketCopyIsSensitive() {
        runBlocking { service().copyPairingTicket("dern-pair:example") }

        assertEquals(listOf(SecretCopyKind.PAIRING_TICKET to "dern-pair:example"), clipboard.secrets)
        assertTrue(clipboard.publics.isEmpty())
    }

    @Test
    fun theTicketsQrCodeIsTheMatrixRustEncoded() {
        val qr = runBlocking { service().pairingTicketQr("dern-pair:example") }

        assertEquals(listOf("dern-pair:example"), functions.encoded)
        assertEquals(2, qr.size)
        assertTrue(qr[0, 0])
        assertFalse(qr[1, 0])
        assertFalse(qr[0, 1])
        assertTrue(qr[1, 1])
    }

    @Test
    fun theDeviceKeyChoiceFollowsTheKeystore() {
        val none = service(Vault(available = false, strongBiometricAvailable = false))
        assertFalse(none.deviceKeyAvailable)
        val screenLockOnly = service(Vault(available = true, strongBiometricAvailable = false))
        assertTrue(screenLockOnly.deviceKeyAvailable)
        assertFalse(screenLockOnly.strongBiometricAvailable)
        assertEquals("Pixel 9", screenLockOnly.suggestedDeviceName())
    }

    @Test
    fun thePairingCodeIsTheRepositorysPendingApproval() {
        val service = service()
        assertEquals(null, service.pendingApproval.value)
        assertEquals(lock.lockEpoch.value, service.lockEpoch.value)
    }
}
