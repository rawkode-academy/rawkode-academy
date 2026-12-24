package academy.rawkode.dern.feature.passkeys

import academy.rawkode.dern.LockStage
import academy.rawkode.dern.core.DernClientInterface
import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.PasskeyChoice
import academy.rawkode.dern.core.PasskeyChoiceOutcome
import academy.rawkode.dern.core.PasskeyChoiceResult
import academy.rawkode.dern.core.PasskeyCreateParams
import academy.rawkode.dern.core.PasskeyCreatedResult
import academy.rawkode.dern.core.PasskeySummary
import academy.rawkode.dern.core.ReauthChallenge
import academy.rawkode.dern.core.ReauthProof
import academy.rawkode.dern.core.ReauthScope
import academy.rawkode.dern.core.ReauthTicket
import academy.rawkode.dern.core.ReceivedPasskey
import academy.rawkode.dern.core.ReceivedPasskeyStatus
import academy.rawkode.dern.core.RecoveryProvider
import academy.rawkode.dern.core.RecoverySettings
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.core.UnlockOrigin
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.data.AutofillCaches
import academy.rawkode.dern.data.BoundedBytes
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.data.DeviceKeyVault
import academy.rawkode.dern.data.DocumentIo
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
import android.net.Uri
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

// A recording Rust client and the platform fakes, so the Passkeys service
// runs over the real DernRepository and ProtectionProvider: the gates under
// test are the production ones, not stand-ins.

/** The passphrase the fake client accepts. */
const val CORRECT_PASSPHRASE = "correct horse battery"

/** A marker inside the fake CXF export, to look for wherever it must not be. */
const val CXF_MARKER = "PRIVATE-KEY-MATERIAL-7f3a"

/** The fake export's body. */
const val CXF_BODY = """{"version":1,"items":[{"credentials":[{"key":"$CXF_MARKER"}]}]}"""

fun passkey(
    rpId: String = "example.com",
    userName: String = "ada",
    algorithm: Long = PasskeyAlgorithm.MlDsa65.coseIdentifier,
    vault: String = "at:space/personal",
) = PasskeySummary(
    vault = vault,
    vaultName = "Personal",
    itemId = "item-$rpId-$userName",
    itemName = "$rpId passkey",
    rpId = rpId,
    rpName = null,
    credentialIdB64 = "credential-$rpId-$userName",
    userHandleB64 = "handle",
    userName = userName,
    userDisplayName = null,
    algorithm = algorithm,
    signCount = 0u,
    attached = false,
    needsRotation = false,
    createdAt = 0u,
    updatedAt = 0u,
)

/** A passkey another app sent, as Rust describes it. */
fun received(
    id: Int,
    collections: List<String> = emptyList(),
    account: String = "",
    status: ReceivedPasskeyStatus = ReceivedPasskeyStatus.NEW,
    hasExtensions: Boolean = false,
) = ReceivedPasskey(
    id = id.toUInt(),
    collections = collections,
    account = account,
    title = "Site $id",
    rpId = if (status == ReceivedPasskeyStatus.BAD_WEBSITE) "" else "site$id.example",
    userName = "ada$id",
    status = status,
    storedIn = if (status == ReceivedPasskeyStatus.STORED) "Personal" else null,
    hasExtensions = hasExtensions,
)

fun vault(reference: String, name: String, role: String) =
    VaultSummary(reference = reference, name = name, owner = "did:plc:owner", itemCount = 0u, warnings = emptyList(), role = role)

/**
 * A [DernClientInterface] that records every call by name and answers the
 * passkey, vault and re-authentication calls as Rust would. Any other call
 * fails, so an unexpected call shows up in [calls] and as a failure.
 */
class FakeClient {
    val calls: MutableList<String> = Collections.synchronizedList(mutableListOf())
    var unlockMethod: UnlockMethod = UnlockMethod.PASSPHRASE
    var passkeys: List<PasskeySummary> = listOf(passkey(), passkey(rpId = "a.example", userName = "bob"))
    var vaults: List<VaultSummary> = listOf(
        vault("at:space/personal", "Personal", "owner"),
        vault("at:space/shared", "Shared", "reader"),
        vault("at:space/team", "Team", "writer"),
    )
    var importFailure: String? = null

    /** The passkeys the next transfer brings, then those Rust still holds. */
    var received: List<ReceivedPasskey> = emptyList()

    /** What saving a passkey comes to, by its id; saved unless named here. */
    val outcomes = mutableMapOf<UInt, PasskeyChoiceOutcome>()
    var choices: List<PasskeyChoice>? = null
    var receivedDocument: String? = null
    var receiveFailure: String? = null

    /** What the last calls received. */
    var beginScopes = mutableListOf<Pair<ReauthScope, Boolean>>()
    var deleted: List<Any?>? = null
    var deleteTicket: ReauthTicket? = null
    var exportTicket: ReauthTicket? = null
    var exportVault: String? = "unset"
    var created: PasskeyCreateParams? = null
    var importedJson: String? = null
    var importedVault: String? = null

    /** Runs inside the named call, before it answers. */
    val during = mutableMapOf<String, () -> Unit>()

    private var lastScope = ReauthScope.EXPORT

    val client: DernClientInterface = Proxy.newProxyInstance(
        DernClientInterface::class.java.classLoader,
        arrayOf(DernClientInterface::class.java),
        InvocationHandler { proxy, method, args -> handle(proxy, method, args) },
    ) as DernClientInterface

    private fun handle(proxy: Any, method: Method, arguments: Array<out Any?>?): Any? {
        when (method.name) {
            "toString" -> return "FakeClient"
            "hashCode" -> return System.identityHashCode(proxy)
            "equals" -> return proxy === arguments?.get(0)
        }
        val name = method.name.substringBefore('-')
        calls += name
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
        "listPasskeys" -> passkeys
        "cachedVaults" -> vaults
        "vaults" -> vaults
        "presenceKeyEnrolledIs" -> true
        "beginReauth" -> {
            lastScope = arguments[0] as ReauthScope
            val acknowledged = arguments[1] as Boolean
            beginScopes += lastScope to acknowledged
            ReauthChallenge(
                nonce = ByteArray(32) { 3 },
                scope = lastScope,
                did = "did:plc:example",
                signedMessage = ByteArray(8) { 4 },
                acknowledgedRisk = acknowledged,
                expiresInSecs = 60u,
            )
        }
        "completeReauth" -> when (val proof = arguments[1] as ReauthProof) {
            is ReauthProof.Passphrase ->
                if (proof.passphrase == CORRECT_PASSPHRASE) ticket() else throw DernException.Failed("wrong passphrase")
            is ReauthProof.PresenceSignature -> ticket()
            else -> throw DernException.Failed("unexpected proof")
        }
        "deletePasskeyWithReauth" -> {
            deleted = listOf(arguments[0], arguments[1], arguments[2])
            deleteTicket = (arguments[3] as ReauthTicket).let { it.copy(id = it.id.copyOf()) }
            Unit
        }
        "exportPasskeysCxfWithReauth" -> {
            exportVault = arguments[0] as String?
            exportTicket = (arguments[1] as ReauthTicket).let { it.copy(id = it.id.copyOf()) }
            CXF_BODY
        }
        "importPasskeysCxf" -> {
            importedVault = arguments[0] as String
            importedJson = arguments[1] as String
            importFailure?.let { throw DernException.Failed(it) }
            listOf(passkey(rpId = "imported.example"), passkey(rpId = "imported.example", userName = "eve"))
        }
        "receivePasskeys" -> {
            receivedDocument = (arguments[0] as ByteArray).decodeToString()
            receiveFailure?.let { throw DernException.Failed(it) }
            received.size.toUInt()
        }
        // Not a suspend function, so it returns the plain JVM integer.
        "receivedPasskeyCount" -> received.size
        "receivedPasskeys" -> received
        "importReceivedPasskeys" -> {
            @Suppress("UNCHECKED_CAST")
            val asked = arguments[0] as List<PasskeyChoice>
            choices = asked
            val results = asked.map { PasskeyChoiceResult(it.id, outcomes[it.id] ?: PasskeyChoiceOutcome.SAVED) }
            val gone = setOf(PasskeyChoiceOutcome.SAVED, PasskeyChoiceOutcome.ALREADY_STORED)
            received = received.filterNot { passkey -> results.any { it.id == passkey.id && it.outcome in gone } }
            results
        }
        "discardReceivedPasskeys" -> {
            received = emptyList()
            Unit
        }
        "createPasskey" -> {
            val params = arguments[0] as PasskeyCreateParams
            created = params
            PasskeyCreatedResult(
                vault = params.vault,
                itemId = "new-item",
                itemName = "${params.rpId} passkey",
                rpId = params.rpId,
                credentialIdB64 = "new-credential",
                attestationObjectB64 = "",
                authenticatorDataB64 = "",
                clientDataJson = "{}",
                clientDataJsonB64 = "",
                publicKeyCoseB64 = "",
                publicKeySpkiB64 = "",
                algorithm = params.pubKeyCredParams.first(),
                authenticatorAttachment = "platform",
                transports = emptyList(),
            )
        }
        else -> throw AssertionError("unexpected client call: $name")
    }

    private fun ticket() = ReauthTicket(id = ByteArray(16) { 1 }, scope = lastScope)
}

/** A lock controller whose epoch the test moves, as Rust's lock listener does. */
class FakeLock : LockController {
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
        epoch.value += 1
    }
}

/** The Storage Access Framework, recording each step. */
class FakeDocuments : DocumentIo {
    val steps: MutableList<String> = Collections.synchronizedList(mutableListOf())
    var picked: Uri? = Uri.parse("content://documents/document/passkeys")
    var localOnly: Boolean? = null
    var written: ByteArray? = null
    var writtenArray: ByteArray? = null
    var opened: BoundedBytes? = null
    var duringPick: () -> Unit = {}

    override suspend fun pickForCreate(name: String, mimeType: String, localOnly: Boolean): Uri? {
        steps += "pickForCreate:$name:$mimeType"
        this.localOnly = localOnly
        duringPick()
        return picked
    }

    override suspend fun write(uri: Uri, bytes: ByteArray) {
        steps += "write"
        writtenArray = bytes
        written = bytes.copyOf()
    }

    override suspend fun delete(uri: Uri) {
        steps += "delete"
    }

    override suspend fun pickForOpen(mimeTypes: List<String>): BoundedBytes? {
        steps += "pickForOpen:${mimeTypes.joinToString(",")}"
        duringPick()
        return opened
    }
}

/** A device key and presence key that always confirm the user, as after a successful prompt. */
class FakeDeviceKeys(override val stored: Boolean = false) : DeviceKeyVault {
    val prompts: MutableList<String> = Collections.synchronizedList(mutableListOf())
    override val available = true
    override val strongBiometricAvailable = true
    override val biometricOnly = false
    override fun deleteStoredKey() {}
    override suspend fun create(biometricOnly: Boolean): StagedDeviceKey = error("not used")
    override suspend fun unwrap(purpose: UnlockPurpose): ByteArray {
        prompts += "unwrap:${purpose.title}"
        return ByteArray(32) { 5 }
    }
}

class FakePresence(private val prompts: MutableList<String>) : PresenceSigner {
    var refuse = false
    override suspend fun publicKey(biometricOnly: Boolean) = PresencePublicKey(ByteArray(91) { 6 }, created = false)
    override suspend fun sign(biometricOnly: Boolean, purpose: UnlockPurpose, message: ByteArray): ByteArray {
        prompts += "sign:${purpose.title}"
        if (refuse) throw IllegalStateException("Authentication was cancelled.")
        return ByteArray(64) { 7 }
    }
}

/** Every fake, the real repository and protection helper over them, and the service under test. */
class PasskeysHarness {
    val client = FakeClient()
    val lock = FakeLock()
    val documents = FakeDocuments()
    val hooks: MutableList<String> = Collections.synchronizedList(mutableListOf())
    val deviceKeys = FakeDeviceKeys()
    val presence = FakePresence(deviceKeys.prompts)

    val repository = DernRepository(
        handle = { client.client },
        lock = lock,
        autofillCaches = AutofillCaches { hooks += "clearLoginIndex after ${client.calls.lastOrNull()}" },
        sync = object : SyncScheduler {
            override val syncChanges = MutableSharedFlow<Unit>()
            override fun scheduleSync() {}
        },
        deviceKeys = deviceKeys,
        signIn = object : SignInLauncher {
            override fun open(url: String) {}
            override fun signInEnded() {}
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

    val service = RepositoryPasskeysService(repository, protection, documents, lock)
}
