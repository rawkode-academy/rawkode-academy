package academy.rawkode.sough

import androidx.fragment.app.FragmentActivity
import io.flutter.plugin.common.MethodCall

internal fun createNativeDispatcher(
    @Suppress("UNUSED_PARAMETER") activity: FragmentActivity,
    @Suppress("UNUSED_PARAMETER") openUrl: (String) -> Unit,
    @Suppress("UNUSED_PARAMETER") onSignInEnded: () -> Unit,
): SoughNativeDispatcher = StubSoughDispatcher

private object StubSoughDispatcher : SoughNativeDispatcher {
    override suspend fun dispatch(call: MethodCall): Any? {
        throw UnsupportedOperationException(
            "Native Rust engine not bundled in stub APK (method=${call.method}).",
        )
    }
}
