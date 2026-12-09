package academy.rawkode.dern

import android.content.Context
import academy.rawkode.dern.autofill.PendingSaveRegistry
import java.io.File

internal fun createNativeRuntime(@Suppress("UNUSED_PARAMETER") dataDir: File): DernNativeRuntime =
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
    }
