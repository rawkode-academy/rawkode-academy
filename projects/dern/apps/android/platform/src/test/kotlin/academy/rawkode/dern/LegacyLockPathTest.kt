package academy.rawkode.dern

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import java.io.File

/** [DernApplication] as the Flutter app runs it: the legacy client, over [FakeSessionRuntime]. */
class LegacyTestApplication : DernApplication() {
    val fake = FakeSessionRuntime()

    override fun createRuntime(dataDir: File, sink: SessionLockSink?): DernNativeRuntime =
        fake.also {
            it.sink = sink
            it.epoch = { lockEpoch.value }
        }
}

/**
 * The Flutter app keeps the legacy client until it is deleted: Kotlin runs
 * the fan-out (epoch first) and then locks the client itself.
 */
@RunWith(RobolectricTestRunner::class)
@Config(application = LegacyTestApplication::class, sdk = [35])
class LegacyLockPathTest {
    private val app: LegacyTestApplication
        get() = RuntimeEnvironment.getApplication() as LegacyTestApplication

    @Before
    fun clearStartUp() {
        app.fake.calls.clear()
    }

    @Test
    fun theLegacyClientGetsNoSessionSink() {
        assertNull(app.fake.sink)
    }

    @Test
    fun lockNowRunsTheFanOutThenLocksTheClient() {
        val before = app.lockEpoch.value

        app.lockNow()

        assertEquals(before + 1, app.lockEpoch.value)
        assertEquals(before + 1, app.fake.epochWhenCachesCleared)
        assertEquals(listOf("onLock", "lockClient"), app.fake.calls.toList())
    }
}
