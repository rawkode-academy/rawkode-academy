package academy.rawkode.dern

import android.content.Context
import academy.rawkode.dern.autofill.PendingSaveRegistry
import java.io.File

// Without dern-mobile there is no client to lock; a lock still runs the
// Kotlin fan-out through the sink, as a session client's listener would.
internal fun createNativeRuntime(
    @Suppress("UNUSED_PARAMETER") context: Context,
    @Suppress("UNUSED_PARAMETER") dataDir: File,
    sink: SessionLockSink?,
): DernNativeRuntime =
    object : DernNativeRuntime {
        override fun clearAutofillCaches() {}

        override fun onLock(context: Context) {
            PendingSaveRegistry.clear()
            DernClipboard.clearIfSensitive(context)
        }

        override fun onAccountReset(context: Context) {
            PendingSaveRegistry.clear()
            DernClipboard.clearIfSensitive(context)
        }

        override fun lockClient() {
            sink?.onLocked()
        }

        override fun lockClientForAccountReset() {
            sink?.onLocked()
        }

        override fun osLocked() {
            sink?.onLocked()
        }
    }
