package academy.rawkode.dern

import androidx.fragment.app.FragmentActivity
import io.flutter.plugin.common.MethodCall
import java.io.File

internal fun createNativeDispatcher(
    activity: FragmentActivity,
    dataDir: File,
    keystore: AndroidKeystoreWrapper,
    openUrl: (String) -> Unit,
    onLock: () -> Unit,
): DernNativeDispatcher = object : DernNativeDispatcher {
    override suspend fun dispatch(call: MethodCall): Any? {
        throw UnsupportedOperationException(
            "Rust dern_mobile native library is not bundled in this APK. " +
                "Build with scripts/flutter.sh apk --with-rust-android.",
        )
    }
}
