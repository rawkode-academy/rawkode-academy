package academy.rawkode.dern.adapters

import academy.rawkode.dern.data.DernFailure
import android.content.ActivityNotFoundException
import android.content.Intent
import android.os.Handler
import android.os.Looper
import androidx.activity.result.ActivityResult
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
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
 * Starts [intent] from the attached activity and suspends until its result
 * arrives. The launcher is registered for this one launch and unregistered
 * as soon as the result arrives or the caller is cancelled.
 */
internal suspend fun ActivityHost.launchForResult(intent: Intent, unavailableText: String): ActivityResult =
    withContext(Dispatchers.Main.immediate) {
        val activity = require()
        val mainThread = Handler(Looper.getMainLooper())
        suspendCancellableCoroutine { continuation ->
            val key = "academy.rawkode.dern.result.$processNonce.${launches.incrementAndGet()}"
            var launcher: ActivityResultLauncher<Intent>? = null
            launcher = activity.activityResultRegistry.register(
                key,
                ActivityResultContracts.StartActivityForResult(),
            ) { result ->
                launcher?.unregister()
                if (continuation.isActive) continuation.resume(result)
            }
            continuation.invokeOnCancellation { mainThread.post { launcher.unregister() } }
            try {
                launcher.launch(intent)
            } catch (_: ActivityNotFoundException) {
                launcher.unregister()
                continuation.resumeWithException(DernFailure.Failed(unavailableText))
            }
        }
    }
