package academy.rawkode.dern.purge

import academy.rawkode.dern.LockStage
import academy.rawkode.dern.core.DernClientInterface
import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.PdsPurgeSummary
import academy.rawkode.dern.core.ReauthChallenge
import academy.rawkode.dern.core.ReauthProof
import academy.rawkode.dern.core.ReauthScope
import academy.rawkode.dern.core.ReauthTicket
import academy.rawkode.dern.core.RecoveryProvider
import academy.rawkode.dern.core.RecoverySettings
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.core.UnlockOrigin
import academy.rawkode.dern.data.AutofillCaches
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.data.DeviceKeyVault
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.PendingApprovals
import academy.rawkode.dern.data.PresencePublicKey
import academy.rawkode.dern.data.PresenceSigner
import academy.rawkode.dern.data.ProtectionProvider
import academy.rawkode.dern.data.RecoveryCeremonies
import academy.rawkode.dern.data.RecoveryCeremony
import academy.rawkode.dern.data.SignInLauncher
import academy.rawkode.dern.data.StagedDeviceKey
import academy.rawkode.dern.data.SyncScheduler
import academy.rawkode.dern.data.UnlockPurpose
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import java.lang.reflect.InvocationHandler
import java.lang.reflect.Method
import java.lang.reflect.Proxy
import java.util.Collections
import kotlin.concurrent.thread
import kotlin.coroutines.Continuation
import kotlin.coroutines.intrinsics.COROUTINE_SUSPENDED
import kotlin.coroutines.intrinsics.intercepted

// A recording Rust client and the platform fakes, so the purge runs over
// the real DernRepository and ProtectionProvider: the re-authentication,
// the Keystore key deletion and the account reset under test are the
// production ones.

/** The passphrase the fake client accepts. */
const val CORRECT_PASSPHRASE = "correct horse battery"

/** The account the fake PDS holds. */
const val ACCOUNT_DID = "did:plc:alice7example"

/** A space reference, to look for wherever the summary must not carry it. */
const val VAULT_SPACE = "at:space/did:plc:alice7example/vault-personal"

fun purgeSummary(did: String = ACCOUNT_DID) = PdsPurgeSummary(
    did = did,
    publicRecordCount = 4u,
    ownedVaultSpaces = listOf(VAULT_SPACE, "at:space/did:plc:alice7example/vault-work"),
    pairingSpaces = listOf("at:space/did:plc:alice7example/pairing-1"),
    sharedVaultSpaces = listOf("at:space/did:plc:bob/vault-shared"),
    spaceRecordCount = 17u,
)

/**
 * A [DernClientInterface] that records every call by name in [events] and
 * answers the purge, sign-in and re-authentication calls as Rust would.
 * Any other call fails.
 */
class FakeClient(private val events: MutableList<String>) {
    var unlockMethod: UnlockMethod = UnlockMethod.PASSPHRASE
    var purgeTicket: ReauthTicket? = null
    var purgeArguments: List<Any?>? = null
    var previewHandle: String? = null
    val beginScopes: MutableList<ReauthScope> = Collections.synchronizedList(mutableListOf())

    /** Runs inside the named call, before it answers. */
    val during = mutableMapOf<String, () -> Unit>()

    val client: DernClientInterface = Proxy.newProxyInstance(
        DernClientInterface::class.java.classLoader,
        arrayOf(DernClientInterface::class.java),
        InvocationHandler { proxy, method, args -> handle(proxy, method, args) },
    ) as DernClientInterface

    val calls: List<String>
        get() = synchronized(events) { events.filter { it.startsWith("client:") }.map { it.removePrefix("client:") } }

    private fun handle(proxy: Any, method: Method, arguments: Array<out Any?>?): Any? {
        when (method.name) {
            "toString" -> return "FakeClient"
            "hashCode" -> return System.identityHashCode(proxy)
            "equals" -> return proxy === arguments?.get(0)
        }
        val name = method.name.substringBefore('-')
        events += "client:$name"
        during[name]?.invoke()
        val suspending = method.parameterTypes.lastOrNull() == Continuation::class.java
        val values = arguments?.let { if (suspending) it.copyOf(it.size - 1) else it } ?: emptyArray()
        return try {
            answer(name, values)
        } catch (e: DernException) {
            if (!suspending) throw e
            // A proxy cannot throw a checked exception its method does not
            // declare: fail the way a real suspend call does, by resuming.
            @Suppress("UNCHECKED_CAST")
            val continuation = (arguments!!.last() as Continuation<Any?>).intercepted()
            thread(name = "fake-client-resume") { continuation.resumeWith(Result.failure(e)) }
            COROUTINE_SUSPENDED
        }
    }

    private fun answer(name: String, arguments: Array<out Any?>): Any? = when (name) {
        "unlockMethod" -> unlockMethod
        "presenceKeyEnrolledIs" -> true
        "previewPurgePds" -> purgeSummary()
        "previewPurgePdsWithSignIn" -> {
            previewHandle = arguments[0] as String
            purgeSummary()
        }
        "beginReauth" -> {
            val scope = arguments[0] as ReauthScope
            beginScopes += scope
            ReauthChallenge(
                nonce = ByteArray(32) { 3 },
                scope = scope,
                did = ACCOUNT_DID,
                signedMessage = ByteArray(8) { 4 },
                acknowledgedRisk = arguments[1] as Boolean,
                expiresInSecs = 60u,
            )
        }
        "completeReauth" -> when (val proof = arguments[1] as ReauthProof) {
            is ReauthProof.Passphrase ->
                if (proof.passphrase == CORRECT_PASSPHRASE) ticket() else throw DernException.Failed("wrong passphrase")
            is ReauthProof.PresenceSignature -> ticket()
            else -> throw DernException.Failed("unexpected proof")
        }
        "purgePdsAndResetWithReauth" -> {
            purgeTicket = (arguments[1] as ReauthTicket).let { it.copy(id = it.id.copyOf()) }
            purgeArguments = listOf(arguments[0], arguments[2])
            if (arguments[0] != ACCOUNT_DID) throw DernException.Failed("confirm DID does not match")
            purgeSummary()
        }
        "purgePdsWithSignIn" -> {
            purgeArguments = listOf(arguments[0], arguments[1])
            if (arguments[1] != ACCOUNT_DID) throw DernException.Failed("confirm DID does not match")
            purgeSummary()
        }
        "cancelPendingOauth" -> Unit
        "submitOauthCallback" -> Unit
        else -> throw AssertionError("unexpected client call: $name")
    }

    private fun ticket() = ReauthTicket(id = ByteArray(16) { 1 }, scope = ReauthScope.PURGE)
}

/** A lock controller whose epoch the test moves, as Rust's lock listener does; it records resets. */
class FakeLock(private val events: MutableList<String>) : LockController {
    val epoch = MutableStateFlow(0L)
    override val lockEpoch: StateFlow<Long> = epoch
    override val screenCaptureAllowed = MutableStateFlow(false)
    override fun allowScreenCapture(allowed: Boolean) {
        screenCaptureAllowed.value = allowed
    }

    override fun lockNow(reason: LockReason) {
        epoch.value += 1
    }

    override fun registerLockHook(stage: LockStage, name: String, hook: () -> Unit): AutoCloseable = AutoCloseable {}
    override fun onUnlocked(origin: UnlockOrigin) {}
    override fun onAccountReset() {
        events += "onAccountReset"
        epoch.value += 1
    }
}

/** A device key that always confirms the user, and records the Keystore key's deletion. */
class FakeDeviceKeys(private val events: MutableList<String>) : DeviceKeyVault {
    val prompts: MutableList<String> = Collections.synchronizedList(mutableListOf())
    override var stored = true
    override val available = true
    override val strongBiometricAvailable = true
    override val biometricOnly = false
    override fun deleteStoredKey() {
        events += "deleteStoredKey"
        stored = false
    }

    override suspend fun create(biometricOnly: Boolean): StagedDeviceKey = error("not used")
    override suspend fun unwrap(purpose: UnlockPurpose): ByteArray {
        prompts += "unwrap:${purpose.title}"
        return ByteArray(32) { 5 }
    }
}

class FakePresence(private val prompts: MutableList<String>) : PresenceSigner {
    override suspend fun publicKey(biometricOnly: Boolean) = PresencePublicKey(ByteArray(91) { 6 }, created = false)
    override suspend fun sign(biometricOnly: Boolean, purpose: UnlockPurpose, message: ByteArray): ByteArray {
        prompts += "sign:${purpose.title}"
        return ByteArray(64) { 7 }
    }
}

/** Every fake, the real repository and protection helper over them, and the service under test. */
class PurgeHarness {
    val events: MutableList<String> = Collections.synchronizedList(mutableListOf())
    val client = FakeClient(events)
    val lock = FakeLock(events)
    val deviceKeys = FakeDeviceKeys(events)
    val presence = FakePresence(deviceKeys.prompts)
    val signInsEnded: MutableList<String> = Collections.synchronizedList(mutableListOf())

    val repository = DernRepository(
        handle = { client.client },
        lock = lock,
        autofillCaches = AutofillCaches {},
        sync = object : SyncScheduler {
            override val syncChanges = MutableSharedFlow<Unit>()
            override fun scheduleSync() {}
        },
        deviceKeys = deviceKeys,
        signIn = object : SignInLauncher {
            override fun open(url: String) {}
            override fun signInEnded() {
                signInsEnded += "ended"
            }
        },
        recovery = RecoveryCeremonies {
            object : RecoveryCeremony {
                override val provider: RecoveryProvider get() = error("not used")
                override fun settings(deviceName: String): RecoverySettings = error("not used")
                override suspend fun <T> perform(block: suspend () -> T): T = block()
            }
        },
        approvals = PendingApprovals(lock),
    )

    val protection = ProtectionProvider(deviceKeys, presence, repository)

    val service = RepositoryPurgeService(repository, protection, lock)
}
