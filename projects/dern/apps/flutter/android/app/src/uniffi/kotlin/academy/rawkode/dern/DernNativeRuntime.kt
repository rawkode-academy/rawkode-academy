package academy.rawkode.dern

import android.content.Context
import academy.rawkode.dern.autofill.LoginIndex
import academy.rawkode.dern.autofill.PendingSaveRegistry
import academy.rawkode.dern.core.DernClient
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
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

    override fun clearAutofillCaches() {
        LoginIndex.clear()
    }

    override fun onLock(context: Context) {
        clearAutofillCaches()
        PendingSaveRegistry.clear()
        DernClipboard.clearIfSensitive(context)
        scope.launch {
            client.lock()
        }
    }

    override fun onAccountReset(context: Context) {
        clearAutofillCaches()
        PendingSaveRegistry.clear()
        DernClipboard.clearIfSensitive(context)
    }
}
