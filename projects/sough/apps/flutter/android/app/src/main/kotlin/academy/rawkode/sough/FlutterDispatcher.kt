package academy.rawkode.sough

import io.flutter.plugin.common.MethodCall

internal interface SoughNativeDispatcher {
    suspend fun dispatch(call: MethodCall): Any?
}

internal class SoughSessionExpiredException(
    message: String,
    cause: Throwable? = null,
) : Exception(message, cause)

internal class SoughBridgeFailedException(
    message: String,
    cause: Throwable? = null,
) : Exception(message, cause)
