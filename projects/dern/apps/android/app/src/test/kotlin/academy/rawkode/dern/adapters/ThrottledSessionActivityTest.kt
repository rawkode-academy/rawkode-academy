package academy.rawkode.dern.adapters

import academy.rawkode.dern.core.DernClientInterface
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Test
import java.lang.reflect.Proxy
import java.util.concurrent.atomic.AtomicInteger

/** Activity reaches Rust at most once per interval, however often the user touches. */
class ThrottledSessionActivityTest {
    private val reports = AtomicInteger()

    private val client = Proxy.newProxyInstance(
        DernClientInterface::class.java.classLoader,
        arrayOf(DernClientInterface::class.java),
    ) { _, method, _ ->
        if (method.name == "recordActivity") reports.incrementAndGet()
        Unit
    } as DernClientInterface

    @Test
    fun reportsOncePerInterval() {
        var nowNanos = 0L
        val activity = ThrottledSessionActivity(
            handle = { client },
            scope = CoroutineScope(Dispatchers.Unconfined),
            io = Dispatchers.Unconfined,
            intervalMillis = 1_000,
            clock = { nowNanos },
        )
        activity.recordActivity()
        repeat(50) {
            nowNanos += 10_000_000
            activity.recordActivity()
        }
        assertEquals(1, reports.get())
        nowNanos += 600_000_000
        activity.recordActivity()
        assertEquals(2, reports.get())
    }
}
