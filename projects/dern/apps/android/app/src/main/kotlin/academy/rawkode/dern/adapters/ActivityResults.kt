package academy.rawkode.dern.adapters

import academy.rawkode.dern.data.DernFailure
import android.content.ActivityNotFoundException
import android.content.Intent
import android.os.Handler
import android.os.Looper
import androidx.activity.result.ActivityResult
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.fragment.app.FragmentActivity
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import java.util.UUID
import java.util.concurrent.atomic.AtomicLong
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

/**
 * A random part of every result key, new in every process. A picker result
 * that arrives in a recreated activity after process death is held by the
 * registry under its old key, which no launcher of this process can ever
 * register again, so it is discarded: the app is locked by then anyway.
 */
private val processNonce: String = UUID.randomUUID().toString()
private val launches = AtomicLong()

/**
 * One launch's result callback, registered under the launch's key on the
 * activity that started it and on every activity attached after it until
 * the result arrives. Main thread only.
 */
internal class PendingResult(private val key: String, private val onResult: (ActivityResult) -> Unit) {
    private val launchers = mutableListOf<ActivityResultLauncher<Intent>>()

    /** Registers the callback on [activity]'s registry and returns its launcher. */
    fun registerOn(activity: FragmentActivity): ActivityResultLauncher<Intent> =
        activity.activityResultRegistry.register(key, ActivityResultContracts.StartActivityForResult()) {
            onResult(it)
        }.also { launchers += it }

    /** Unregisters the callback from every registry it was registered on. */
    fun unregister() {
        launchers.forEach { it.unregister() }
        launchers.clear()
    }
}

/**
 * Starts [intent] from the attached activity and suspends until its result
 * arrives. The callback is registered for this one launch, on the attached
 * activity and on any activity attached after it (one recreated while the
 * other app's window is open), and unregistered as soon as the result
 * arrives or the caller is cancelled. The launch is announced to
 * [ActivityHost.foreignActivities], so the session does not lock while the
 * other app's window covers Dern.
 */
internal suspend fun ActivityHost.launchForResult(intent: Intent, unavailableText: String): ActivityResult =
    withContext(Dispatchers.Main.immediate) {
        val activity = require()
        val mainThread = Handler(Looper.getMainLooper())
        suspendCancellableCoroutine { continuation ->
            val key = "academy.rawkode.dern.result.$processNonce.${launches.incrementAndGet()}"
            lateinit var pending: PendingResult
            fun end() {
                pending.unregister()
                forget(pending)
                foreignActivities?.stopExpectingForeignActivity()
            }
            pending = PendingResult(key) { result ->
                end()
                if (continuation.isActive) continuation.resume(result)
            }
            val launcher = pending.registerOn(activity)
            track(pending)
            continuation.invokeOnCancellation { mainThread.post { end() } }
            try {
                foreignActivities?.expectForeignActivity()
                launcher.launch(intent)
            } catch (_: ActivityNotFoundException) {
                end()
                continuation.resumeWithException(DernFailure.Failed(unavailableText))
            }
        }
    }
