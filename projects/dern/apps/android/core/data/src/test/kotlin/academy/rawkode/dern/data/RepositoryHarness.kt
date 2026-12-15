package academy.rawkode.dern.data

import academy.rawkode.dern.LockHooks
import academy.rawkode.dern.LockStage
import academy.rawkode.dern.core.DernClientInterface
import academy.rawkode.dern.core.GeneratorParams
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.PasskeySetup
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.ReauthChallenge
import academy.rawkode.dern.core.ReauthProof
import academy.rawkode.dern.core.ReauthScope
import academy.rawkode.dern.core.ReauthTicket
import academy.rawkode.dern.core.RecoveryProvider
import academy.rawkode.dern.core.RecoverySettings
import academy.rawkode.dern.core.RichItemInput
import academy.rawkode.dern.core.UnlockOrigin
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import java.lang.reflect.InvocationHandler
import java.lang.reflect.InvocationTargetException
import java.lang.reflect.Method
import java.lang.reflect.Modifier
import java.lang.reflect.ParameterizedType
import java.lang.reflect.Proxy
import java.lang.reflect.Type
import java.lang.reflect.WildcardType
import java.util.Collections
import kotlin.coroutines.Continuation
import kotlin.concurrent.thread
import kotlin.coroutines.intrinsics.COROUTINE_SUSPENDED
import kotlin.coroutines.intrinsics.intercepted
import kotlin.coroutines.intrinsics.suspendCoroutineUninterceptedOrReturn

// Fakes and reflection helpers that let a test drive every public method of
// DernRepository against a recording client, so a method added later is
// covered without editing the tests.

/** One call the fake client or functions received, and the thread it ran on. */
data class ClientCall(val name: String, val thread: Thread)

/** What the fakes saw, in order. */
class Recorder {
    val clientCalls: MutableList<ClientCall> = Collections.synchronizedList(mutableListOf())
    val hooks: MutableList<String> = Collections.synchronizedList(mutableListOf())

    fun clientNames(): List<String> = synchronized(clientCalls) { clientCalls.map { it.name } }

    fun hookNames(): List<String> = synchronized(hooks) { hooks.toList() }
}

/** The Kotlin name of a JVM method, without the mangling inline-class parameters add. */
val Method.kotlinName: String
    get() = name.substringBefore('-')

private val unsafe: Any by lazy {
    val field = Class.forName("sun.misc.Unsafe").getDeclaredField("theUnsafe")
    field.isAccessible = true
    field.get(null)
}

/** An instance of [type] made without running a constructor. */
private fun allocate(type: Class<*>): Any =
    Class.forName("sun.misc.Unsafe").getMethod("allocateInstance", Class::class.java).invoke(unsafe, type)

/** Concrete values for the abstract and validated types the repository takes. */
private fun sample(type: Class<*>): Any? = when (type) {
    Protection::class.java -> Protection.Passphrase("correct horse")
    SecretInput::class.java -> SecretInput.adopt("correct horse".toCharArray())
    PasskeySetup::class.java -> PasskeySetup.Recover
    GeneratorParams::class.java -> GeneratorParams.SshKey("test")
    SecretInput::class.java -> SecretInput.adopt("typed secret".toCharArray())
    ReauthChallenge::class.java -> ReauthChallenge(
        nonce = ByteArray(32),
        scope = ReauthScope.EXPORT,
        did = "did:plc:example",
        signedMessage = ByteArray(8),
        acknowledgedRisk = false,
        expiresInSecs = 60u,
    )
    ReauthTicket::class.java -> ReauthTicket(ByteArray(16) { 1 }, ReauthScope.EXPORT)
    ReauthProof::class.java -> ReauthProof.PresenceSignature(ByteArray(64) { 2 })
    RichItemInput::class.java -> RichItemInput(
        name = "Example",
        kind = "#Login",
        fields = emptyList(),
        notes = null,
        tags = emptyList(),
        favorite = false,
        archived = false,
        urls = emptyList(),
        sections = emptyList(),
    )
    else -> null
}

/** A plausible, non-null value of [type], for arguments and fake results alike. */
fun valueOf(type: Type): Any? {
    val raw: Class<*> = when (type) {
        is Class<*> -> type
        is ParameterizedType -> type.rawType as Class<*>
        is WildcardType -> return valueOf(type.lowerBounds.firstOrNull() ?: type.upperBounds.first())
        else -> error("unsupported type $type")
    }
    sample(raw)?.let { return it }
    return when {
        raw == Void.TYPE -> null
        raw == Unit::class.java -> Unit
        raw == String::class.java -> "value"
        raw == java.lang.Boolean.TYPE || raw == java.lang.Boolean::class.java -> false
        raw == java.lang.Long.TYPE || raw == java.lang.Long::class.java -> 0L
        raw == Integer.TYPE || raw == Integer::class.java -> 0
        raw == java.lang.Short.TYPE || raw == java.lang.Short::class.java -> 0.toShort()
        raw == java.lang.Byte.TYPE || raw == java.lang.Byte::class.java -> 0.toByte()
        raw == ByteArray::class.java -> ByteArray(4) { 7 }
        raw == Any::class.java -> Unit
        List::class.java.isAssignableFrom(raw) -> emptyList<Any>()
        raw == Function1::class.java -> { _: Any? -> }
        raw.isEnum -> raw.enumConstants.first()
        raw.isInterface -> fakeInterface(raw)
        else -> allocate(raw)
    }
}

private fun fakeInterface(type: Class<*>): Any = Proxy.newProxyInstance(type.classLoader, arrayOf(type)) { proxy, method, args ->
    objectMethod(proxy, method, args) ?: valueOf(resultType(method))
}

private fun objectMethod(proxy: Any, method: Method, args: Array<out Any?>?): Any? = when (method.name) {
    "toString" -> if (method.parameterCount == 0) "Fake" else null
    "hashCode" -> if (method.parameterCount == 0) System.identityHashCode(proxy) else null
    "equals" -> if (method.parameterCount == 1) proxy === args?.get(0) else null
    else -> null
}

/** Whether [method] is a Kotlin `suspend` function. */
val Method.isSuspend: Boolean
    get() = parameterTypes.lastOrNull() == Continuation::class.java

/** The Kotlin result type of [method], looking through a suspend function's continuation. */
fun resultType(method: Method): Type =
    if (method.isSuspend) {
        val continuation = method.genericParameterTypes.last() as ParameterizedType
        continuation.actualTypeArguments.first()
    } else {
        method.genericReturnType
    }

/**
 * A [DernClientInterface] that records every call and returns a plausible
 * value. [behaviour] overrides a method by name: it may block, throw or
 * return its own value.
 */
fun recordingClient(
    recorder: Recorder,
    behaviour: Map<String, (Array<out Any?>) -> Any?> = emptyMap(),
    onEveryCall: () -> Unit = {},
): DernClientInterface {
    val handler = InvocationHandler { proxy, method, args ->
        objectMethod(proxy, method, args)?.let { return@InvocationHandler it }
        recorder.clientCalls += ClientCall(method.kotlinName, Thread.currentThread())
        onEveryCall()
        respond(method, args, behaviour[method.kotlinName])
    }
    return Proxy.newProxyInstance(
        DernClientInterface::class.java.classLoader,
        arrayOf(DernClientInterface::class.java),
        handler,
    ) as DernClientInterface
}

/** [DernFunctions] that records like [recordingClient]. */
fun recordingFunctions(
    recorder: Recorder,
    behaviour: Map<String, (Array<out Any?>) -> Any?> = emptyMap(),
    onEveryCall: () -> Unit = {},
): DernFunctions = Proxy.newProxyInstance(
    DernFunctions::class.java.classLoader,
    arrayOf(DernFunctions::class.java),
) { proxy, method, args ->
    objectMethod(proxy, method, args) ?: run {
        recorder.clientCalls += ClientCall(method.kotlinName, Thread.currentThread())
        onEveryCall()
        respond(method, args, behaviour[method.kotlinName])
    }
} as DernFunctions

/**
 * The fake's answer: [override]'s value, or a plausible one. A proxy may not
 * throw a checked exception its interface does not declare, and Kotlin
 * suspend functions declare none, so a suspend call fails the way a real
 * one does: it suspends and resumes its continuation with the exception.
 */
private fun respond(method: Method, args: Array<out Any?>?, override: ((Array<out Any?>) -> Any?)?): Any? {
    if (override == null) return valueOf(resultType(method))
    return try {
        override(args?.let { if (method.isSuspend) it.copyOf(it.size - 1) else it } ?: emptyArray())
    } catch (e: Exception) {
        if (!method.isSuspend || e is RuntimeException) throw e
        @Suppress("UNCHECKED_CAST")
        val continuation = (args!!.last() as Continuation<Any?>).intercepted()
        thread(name = "fake-resume") { continuation.resumeWith(Result.failure(e)) }
        COROUTINE_SUSPENDED
    }
}

/**
 * A lock controller whose epoch the test moves, recording the hooks it
 * receives. A lock runs the fan-out as the app's listener does: the epoch
 * first, then the registered lock hooks.
 */
class FakeLockController(private val recorder: Recorder) : LockController {
    val epoch = MutableStateFlow(0L)
    override val lockEpoch: StateFlow<Long> = epoch
    override val screenCaptureAllowed = MutableStateFlow(false)
    val lockHooks = LockHooks()

    override fun allowScreenCapture(allowed: Boolean) {
        screenCaptureAllowed.value = allowed
    }

    /** When true, [lockNow] only queues the request, as the session-event queue does, until [awaitLockRequests]. */
    var queueLocks = false
    private var queuedLocks = 0

    override fun lockNow(reason: LockReason) {
        if (queueLocks) {
            queuedLocks += 1
            return
        }
        runLock()
    }

    override suspend fun awaitLockRequests() {
        while (queuedLocks > 0) {
            queuedLocks -= 1
            runLock()
        }
    }

    /** Rust locked and its listener runs: the epoch first, then the hooks. */
    private fun runLock() {
        epoch.value += 1
        recorder.hooks += "lockNow"
        lockHooks.runAll { it.run() }
    }

    override fun registerLockHook(stage: LockStage, name: String, hook: () -> Unit): AutoCloseable =
        lockHooks.register(stage, name, hook)

    override fun onUnlocked(origin: UnlockOrigin) {
        recorder.hooks += "onUnlocked:$origin"
    }

    override fun onAccountReset() {
        epoch.value += 1
        recorder.hooks += "onAccountReset"
        lockHooks.runAll { it.run() }
    }
}

/** Every fake the repository needs, recording into one [Recorder]. */
class Fakes(
    val recorder: Recorder = Recorder(),
    clientBehaviour: Map<String, (Array<out Any?>) -> Any?> = emptyMap(),
    functionBehaviour: Map<String, (Array<out Any?>) -> Any?> = emptyMap(),
    onEveryCall: (Fakes) -> Unit = {},
) {
    val lock = FakeLockController(recorder)
    val client = recordingClient(recorder, clientBehaviour) { onEveryCall(this) }
    val functions = recordingFunctions(recorder, functionBehaviour) { onEveryCall(this) }
    val syncChanges = MutableSharedFlow<Unit>(extraBufferCapacity = 8)
    val autofill = AutofillCaches { recorder.hooks += "clearLoginIndex" }
    val sync = object : SyncScheduler {
        override val syncChanges = this@Fakes.syncChanges
        override fun scheduleSync() {
            recorder.hooks += "scheduleSync"
        }
    }
    val deviceKeys = DeviceKeyStorage { recorder.hooks += "deleteStoredKey" }
    val signIn = object : SignInLauncher {
        override fun open(url: String) {
            recorder.hooks += "openSignIn"
        }

        override fun signInEnded() {
            recorder.hooks += "signInEnded"
        }
    }
    val recovery = RecoveryCeremonies {
        object : RecoveryCeremony {
            override val provider: RecoveryProvider = valueOf(RecoveryProvider::class.java) as RecoveryProvider
            override fun settings(deviceName: String): RecoverySettings =
                valueOf(RecoverySettings::class.java) as RecoverySettings
            override suspend fun <T> perform(block: suspend () -> T): T = block()
        }
    }
    val approvals = PendingApprovals(lock)

    fun repository(io: CoroutineDispatcher): DernRepository = DernRepository(
        handle = { client },
        lock = lock,
        autofillCaches = autofill,
        sync = sync,
        deviceKeys = deviceKeys,
        signIn = signIn,
        recovery = recovery,
        approvals = approvals,
        functions = functions,
        io = io,
    )
}

/** Public repository methods that are not client calls. */
private val notClientCalls = setOf(
    "call", "getSyncChanges", "getOutboxChanges", "getSessionExpiries", "getApprovals", "observeVaults", "lock", "scheduleSync",
)

/** Every public client-calling method of [DernRepository], in a stable order. */
fun repositoryMethods(): List<Method> = DernRepository::class.java.declaredMethods
    .filter { Modifier.isPublic(it.modifiers) && !it.isSynthetic && !it.isBridge }
    .filter { !Modifier.isStatic(it.modifiers) }
    .filter { it.kotlinName !in notClientCalls }
    .sortedBy { it.name }

/** Plausible arguments for [method], without its continuation. */
fun argumentsFor(method: Method, overrides: Map<Class<*>, Any?> = emptyMap()): Array<Any?> {
    val types = if (method.isSuspend) method.genericParameterTypes.dropLast(1) else method.genericParameterTypes.toList()
    return types.map { type ->
        val raw = (type as? ParameterizedType)?.rawType ?: type
        if (overrides.containsKey(raw)) overrides[raw] else valueOf(type)
    }.toTypedArray()
}

/** Calls [method] on [target] with [arguments], suspending if it is a suspend function. */
suspend fun invokeRepository(method: Method, target: Any, arguments: Array<Any?>): Any? = try {
    if (method.isSuspend) {
        suspendCoroutineUninterceptedOrReturn { continuation ->
            method.invoke(target, *arguments, continuation)
        }
    } else {
        method.invoke(target, *arguments)
    }
} catch (e: InvocationTargetException) {
    throw e.targetException
}
