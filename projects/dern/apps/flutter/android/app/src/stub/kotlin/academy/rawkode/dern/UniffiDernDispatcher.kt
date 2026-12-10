package academy.rawkode.dern

import androidx.fragment.app.FragmentActivity
import io.flutter.plugin.common.MethodCall
import java.io.File

internal fun createNativeDispatcher(
    @Suppress("UNUSED_PARAMETER") activity: FragmentActivity,
    @Suppress("UNUSED_PARAMETER") dataDir: File,
    @Suppress("UNUSED_PARAMETER") keystore: AndroidKeystoreWrapper,
    @Suppress("UNUSED_PARAMETER") openUrl: (String) -> Unit,
    @Suppress("UNUSED_PARAMETER") onSignInEnded: () -> Unit,
    @Suppress("UNUSED_PARAMETER") onLock: () -> Unit,
): DernNativeDispatcher = object : DernNativeDispatcher {
    override suspend fun dispatch(call: MethodCall): Any? {
        throw UnsupportedOperationException(
            "Rust dern_mobile native library is not bundled in this APK. " +
                "Build with scripts/flutter.sh apk --with-rust-android.",
        )
    }
}
