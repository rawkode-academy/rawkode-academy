package academy.rawkode.dern

import android.content.Context
import academy.rawkode.dern.autofill.LoginIndex
import academy.rawkode.dern.autofill.PendingSaveRegistry
import academy.rawkode.dern.core.DernClient
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.launch
import java.io.File

internal fun createNativeRuntime(dataDir: File): DernNativeRuntime =
    UniffiDernNativeRuntime(dataDir)

internal val DernApplication.client: DernClient
    get() = (runtime as UniffiDernNativeRuntime).client

private class UniffiDernNativeRuntime(
    dataDir: File,
) : DernNativeRuntime {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    val client: DernClient by lazy {
        dataDir.mkdirs()
        DernClient(dataDir.path)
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
        scope.launch {
            client.lock()
        }
    }

    override fun onAccountReset(context: Context) {
        stopSync()
        clearAutofillCaches()
        PendingSaveRegistry.clear()
        DernClipboard.clearIfSensitive(context)
    }
}
