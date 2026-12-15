package academy.rawkode.dern

import android.content.Context
import academy.rawkode.dern.autofill.LoginIndex
import academy.rawkode.dern.autofill.PendingSaveRegistry
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.LockListener
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.SessionConfiguration
import academy.rawkode.dern.core.SessionProcess
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import java.io.File

internal fun createNativeRuntime(context: Context, dataDir: File, sink: SessionLockSink?): DernNativeRuntime =
    UniffiDernNativeRuntime(context.applicationContext, dataDir, sink)

/** A runtime that holds the process's [DernClient]; the sheets' tests supply a fake one. */
internal interface ClientRuntime {
    val client: DernClient
}

val DernApplication.client: DernClient
    get() = (runtime as ClientRuntime).client

/**
 * Locks for [reason]. With Rust owning the session this only asks Rust to
 * lock, and the lock listener runs Kotlin's fan-out; a legacy client has no
 * reasons and locks as [DernApplication.lockNow] does.
 */
fun DernApplication.lockNow(reason: LockReason) {
    val native = runtime
    if (rustOwnsSession && native is UniffiDernNativeRuntime) {
        native.lockWithReason(reason)
    } else {
        lockNow()
    }
}

private class UniffiDernNativeRuntime(
    private val context: Context,
    dataDir: File,
    private val sink: SessionLockSink?,
) : DernNativeRuntime, ClientRuntime {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val clipboardScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    /**
     * With a [sink], a `withSession` client (Rust owns the deadlines and
     * calls the lock listener on every lock); without one, the legacy
     * client the Flutter app drives.
     */
    override val client: DernClient by lazy {
        dataDir.mkdirs()
        if (sink == null) {
            DernClient(dataDir.path)
        } else {
            // The constructor is async only to spawn Rust's idle task; it
            // awaits nothing.
            val session = runBlocking {
                DernClient.withSession(dataDir.path, SessionConfiguration(null, SessionProcess.APP))
            }
            session.registerLockListener(
                object : LockListener {
                    override fun onLocked(reason: LockReason) {
                        sink.onLocked()
                    }
                },
            )
            // Rust owns the clipboard policy; DernClipboard only writes,
            // answers ownership and clears. Its timer and alarm ask Rust to
            // expire the clip.
            session.registerClipboardSink(DernClipboardSink(context) { expireClipboard {} })
            session
        }
    }

    // Session events run one at a time, in the order they happened: a
    // foreground must never overtake the background before it.
    private val sessionEvents = Channel<suspend (DernClient) -> Unit>(Channel.UNLIMITED)

    init {
        if (sink != null) {
            CoroutineScope(SupervisorJob() + Dispatchers.IO).launch {
                for (event in sessionEvents) {
                    try {
                        event(client)
                    } catch (e: CancellationException) {
                        throw e
                    } catch (_: Exception) {
                        // A failed event leaves Rust's deadline as it was;
                        // the next call checks it again.
                    }
                }
            }
        }
    }

    private fun sessionEvent(event: suspend (DernClient) -> Unit) {
        if (sink != null) sessionEvents.trySend(event)
    }

    fun lockWithReason(reason: LockReason) = sessionEvent { it.lockWithReason(reason) }

    override fun lockClient() {
        if (sink == null) {
            scope.launch { client.lock() }
        } else {
            lockWithReason(LockReason.EXPLICIT)
        }
    }

    override fun lockClientForAccountReset() = lockWithReason(LockReason.ACCOUNT_RESET)

    override fun osLocked() = sessionEvent { it.osLocked() }

    override fun appBackgrounded() = sessionEvent { it.appBackgrounded() }

    override fun appForegrounded() = sessionEvent { it.appForegrounded() }

    override suspend fun awaitSessionEvents() {
        if (sink == null) return
        val applied = CompletableDeferred<Unit>()
        sessionEvents.trySend { applied.complete(Unit) }
        applied.await()
    }

    override fun expireClipboard(onDone: () -> Unit) {
        if (sink == null) {
            onDone()
            return
        }
        // Not a session event: a wipe must not wait behind a queued lock,
        // and Rust's clipboard mutex orders it against copies and locks.
        clipboardScope.launch {
            try {
                client.expireClipboard()
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                // The record stays on disk; the next start or lock retries.
            } finally {
                onDone()
            }
        }
    }

    override fun checkSession(onChecked: (Long?) -> Unit) {
        if (sink == null) {
            onChecked(null)
            return
        }
        sessionEvent { client ->
            val nextWake = try {
                client.sessionState().nextWakeBootSecs?.let { it.toLong() * MILLIS_PER_SECOND }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                null
            }
            onChecked(nextWake)
        }
    }

    override val syncChanges = MutableSharedFlow<Unit>(extraBufferCapacity = 1)
    private var syncJob: Job? = null
    private var requested = false

    // One publisher per unlocked session. Only the encrypted outbox survives
    // process death. Unlock retries it without requiring a background key.
    @Synchronized
    override fun scheduleSync() {
        requested = true
        syncChanges.tryEmit(Unit)
        if (syncJob?.isActive == true) return
        syncJob = scope.launch(Dispatchers.IO) {
            var waitMs = 1500L
            while (true) {
                delay(waitMs)
                synchronized(this@UniffiDernNativeRuntime) { requested = false }
                val retry = try {
                    val work = client.pendingWrites(null).filter { it.conflict == null }
                    var deferred = false
                    var changed = false
                    for (vault in work.map { it.vault }.distinct()) {
                        try {
                            val report = client.flushOutbox(vault)
                            if (report.deferredCount > 0u) deferred = true
                            if (report.syncedCount > 0u || report.conflictCount > 0u) changed = true
                        } catch (e: CancellationException) {
                            throw e
                        } catch (_: Exception) {
                            deferred = true
                        }
                    }
                    if (changed) {
                        LoginIndex.clear()
                        syncChanges.emit(Unit)
                    }
                    deferred
                } catch (e: CancellationException) {
                    throw e
                } catch (_: Exception) {
                    true
                }
                synchronized(this@UniffiDernNativeRuntime) {
                    if (syncJob != coroutineContext[Job]) return@launch
                    if (!requested && !retry) {
                        syncJob = null
                        return@launch
                    }
                    waitMs = if (requested) 1500L else (waitMs * 2).coerceAtMost(60000L)
                }
            }
        }
    }

    @Synchronized
    private fun stopSync() {
        syncJob?.cancel()
        syncJob = null
    }

    override fun clearAutofillCaches() {
        LoginIndex.clear()
    }

    override fun onLock(context: Context) {
        stopSync()
        clearAutofillCaches()
        PendingSaveRegistry.clear()
        DernClipboard.clearIfSensitive(context)
    }

    override fun onAccountReset(context: Context) {
        stopSync()
        clearAutofillCaches()
        PendingSaveRegistry.clear()
        DernClipboard.clearIfSensitive(context)
    }

    private companion object {
        const val MILLIS_PER_SECOND = 1_000L
    }
}
