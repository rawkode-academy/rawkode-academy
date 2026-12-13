package academy.rawkode.sough

import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ArticlePriorityHandlerTest {
    @Test
    fun rankIsLazyBoundedAndHandlesUnavailableModels() = runBlocking {
        var calls = 0
        val handler = ArticlePriorityHandler({ error("Unexpected preference access") }, this) {
            calls++
            when (it) {
                "unsupported" -> null
                "failure" -> error("Model unavailable")
                else -> "Maybe|Related"
            }
        }

        suspend fun rank(input: String): Any? {
            val reply = CompletableDeferred<Any?>()
            handler.onMethodCall(MethodCall("rank", input), object : MethodChannel.Result {
                override fun success(result: Any?) { reply.complete(result) }
                override fun error(code: String, message: String?, details: Any?) = error(code)
                override fun notImplemented() = error("Missing handler")
            })
            return withTimeout(5000) { reply.await() }
        }

        assertNull(rank("x".repeat(6001)))
        assertEquals(0, calls)
        assertNull(rank("unsupported"))
        assertNull(rank("failure"))
        assertEquals("Maybe|Related", rank("article"))
        assertEquals(3, calls)
    }
}
