package academy.rawkode.sough

import android.app.Application
import java.io.File

class SoughApplication : Application() {
    val soughDataDir: File by lazy {
        File(filesDir, "sough").apply { mkdirs() }
    }

    internal val runtime: SoughNativeRuntime by lazy {
        createNativeRuntime(soughDataDir)
    }
}
