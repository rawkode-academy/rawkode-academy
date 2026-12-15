package academy.rawkode.dern

import android.app.AlarmManager
import android.content.Context
import android.content.Intent
import android.os.Looper
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.util.ReflectionHelpers
import java.io.File
import java.time.Duration
import java.util.Collections

/**
 * A runtime that records what [DernApplication] asks of the client. Rust
 * runs its own fan-out and then calls the lock listener; [rustLocked]
 * plays that call.
 */
class FakeSessionRuntime : DernNativeRuntime {
    val calls: MutableList<String> = Collections.synchronizedList(mutableListOf())
    var sink: SessionLockSink? = null
    var epoch: () -> Long = { -1L }
    var epochWhenCachesCleared: Long? = null
    var nextWakeMillis: Long? = null

    override fun clearAutofillCaches() {
        calls += "clearAutofillCaches"
    }

    override fun onLock(context: Context) {
        // The real runtime clears the LoginIndex here.
        epochWhenCachesCleared = epoch()
        calls += "onLock"
    }

    override fun onAccountReset(context: Context) {
        calls += "onAccountReset"
    }

    override fun lockClient() {
        calls += "lockClient"
    }

    override fun lockClientForAccountReset() {
        calls += "lockClientForAccountReset"
    }

    override fun osLocked() {
        calls += "osLocked"
    }

    override fun appBackgrounded() {
        calls += "appBackgrounded"
    }

    override fun appForegrounded() {
        calls += "appForegrounded"
    }

    override fun checkSession(onChecked: (Long?) -> Unit) {
        calls += "checkSession"
        onChecked(nextWakeMillis)
    }

    override suspend fun awaitSessionEvents() {
        calls += "awaitSessionEvents"
    }

    override fun expireClipboard(onDone: () -> Unit) {
        calls += "expireClipboard"
        onDone()
    }

    /** Rust finished its fan-out and calls the listener. */
    fun rustLocked() {
        sink!!.onLocked()
    }
}

/** [DernApplication] with Rust owning the session, over [FakeSessionRuntime]. */
class SessionTestApplication : DernApplication() {
    override val rustOwnsSession: Boolean = true
    val fake = FakeSessionRuntime()

    override fun createRuntime(dataDir: File, sink: SessionLockSink?): DernNativeRuntime =
        fake.also {
            it.sink = sink
            it.epoch = { lockEpoch.value }
        }
}

/**
 * The single lock path of the native app: [DernApplication.lockNow] only
 * asks Rust to lock, every lock reaches Kotlin through Rust's listener,
 * whose fan-out bumps the epoch before any hook, and the platform hooks
 * (lifecycle, screen-off, the wake-up alarm) only report to Rust.
 */
@RunWith(RobolectricTestRunner::class)
@Config(application = SessionTestApplication::class, sdk = [35])
class SessionLockPathTest {
    private val app: SessionTestApplication
        get() = RuntimeEnvironment.getApplication() as SessionTestApplication

    private val fake: FakeSessionRuntime
        get() = app.fake

    @Before
    fun clearStartUp() {
        fake.calls.clear()
    }

    @Test
    fun theSessionSinkIsPassedOnlyWhenRustOwnsTheSession() {
        assertNotNull(fake.sink)
    }

    @Test
    fun lockNowOnlyAsksRustToLock() {
        val before = app.lockEpoch.value

        app.lockNow()

        assertEquals(listOf("lockClient"), fake.calls.toList())
        // Nothing in Kotlin moves until Rust's listener says the lock ran.
        assertEquals(before, app.lockEpoch.value)
    }

    @Test
    fun theListenerBumpsTheEpochBeforeEveryHookAndBeforeTheLoginIndexIsCleared() {
        val before = app.lockEpoch.value
        val seen = mutableListOf<Pair<String, Long>>()
        for (stage in LockStage.entries) {
            app.lockHooks.register(stage, stage.name) { seen += stage.name to app.lockEpoch.value }
        }

        fake.rustLocked()
        idleMainLooper()

        assertEquals(before + 1, fake.epochWhenCachesCleared)
        assertEquals(LockStage.entries.map { it.name }, seen.map { it.first })
        assertTrue(seen.all { it.second == before + 1 })
    }

    @Test
    fun aThrowingHookDoesNotStopTheLock() {
        var later = false
        app.allowScreenCapture(true)
        app.lockHooks.register(LockStage.Approvals, "throws") { throw IllegalStateException("boom") }
        app.lockHooks.register(LockStage.Interface, "later") { later = true }
        val before = app.lockEpoch.value

        fake.rustLocked()
        idleMainLooper()

        assertEquals(before + 1, app.lockEpoch.value)
        assertTrue(fake.calls.contains("onLock"))
        assertFalse(app.screenCaptureAllowed.value)
        assertTrue(later)
    }

    @Test
    fun everyLockForbidsScreenshotsAndCancelsTheWakeUp() {
        fake.nextWakeMillis = 5_000_000L
        app.checkSessionDeadline()
        assertNotNull(alarms().peekNextScheduledAlarm())
        app.allowScreenCapture(true)

        fake.rustLocked()

        assertFalse(app.screenCaptureAllowed.value)
        assertNull(alarms().peekNextScheduledAlarm())
    }

    @Test
    fun screenOffTellsRustTheOsLocked() {
        app.sendBroadcast(Intent(Intent.ACTION_SCREEN_OFF).setPackage(app.packageName))
        idleMainLooper()

        assertEquals(listOf("osLocked"), fake.calls.toList())
    }

    @Test
    fun anAccountResetLocksThroughRust() {
        val before = app.lockEpoch.value

        app.onAccountReset()

        assertEquals(listOf("lockClientForAccountReset"), fake.calls.toList())
        assertEquals(before, app.lockEpoch.value)
    }

    @Test
    fun theMainActivityReportsForegroundAndBackgroundAndSheetsDoNot() {
        val main = Robolectric.buildActivity(MainActivity::class.java).get()
        val sheet = Robolectric.buildActivity(SheetStandInActivity::class.java).get()

        app.lifecycleCallbacks.onActivityStarted(main)
        app.lifecycleCallbacks.onActivityStarted(sheet)
        app.lifecycleCallbacks.onActivityStopped(sheet)
        app.lifecycleCallbacks.onActivityStopped(main)

        assertEquals(
            listOf("appForegrounded", "checkSession", "checkSession", "checkSession", "appBackgrounded", "checkSession"),
            fake.calls.toList(),
        )
    }

    @Test
    fun aConfigurationChangeIsNotATripToTheBackground() {
        val main = Robolectric.buildActivity(MainActivity::class.java).get()
        app.lifecycleCallbacks.onActivityStarted(main)
        ReflectionHelpers.setField(main, "mChangingConfigurations", true)

        app.lifecycleCallbacks.onActivityStopped(main)

        assertFalse(fake.calls.contains("appBackgrounded"))
    }

    @Test
    fun aForeignActivityTheAppStartedIsNotATripToTheBackground() {
        val main = Robolectric.buildActivity(MainActivity::class.java).get()
        app.lifecycleCallbacks.onActivityStarted(main)

        // A picker, Custom Tab or passkey ceremony covers the main activity.
        app.expectForeignActivity()
        app.lifecycleCallbacks.onActivityStopped(main)
        assertFalse(fake.calls.contains("appBackgrounded"))

        // Its result brings the main activity back; the exemption is spent.
        app.lifecycleCallbacks.onActivityStarted(main)
        app.lifecycleCallbacks.onActivityStopped(main)
        assertEquals(1, fake.calls.count { it == "appBackgrounded" })
    }

    @Test
    fun anExpectationCoversOneStopOnly() {
        val main = Robolectric.buildActivity(MainActivity::class.java).get()
        val sheet = Robolectric.buildActivity(SheetStandInActivity::class.java).get()
        app.lifecycleCallbacks.onActivityStarted(main)
        app.expectForeignActivity()
        app.lifecycleCallbacks.onActivityStopped(main)

        // A sheet coming and going never renews it, and the next trip locks.
        app.lifecycleCallbacks.onActivityStarted(sheet)
        app.lifecycleCallbacks.onActivityStopped(sheet)
        app.lifecycleCallbacks.onActivityStarted(main)
        app.lifecycleCallbacks.onActivityStopped(main)

        assertEquals(1, fake.calls.count { it == "appBackgrounded" })
    }

    @Test
    fun anExpectationLapsesAfterItsWindow() {
        val main = Robolectric.buildActivity(MainActivity::class.java).get()
        app.lifecycleCallbacks.onActivityStarted(main)
        app.expectForeignActivity()

        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(11))
        app.lifecycleCallbacks.onActivityStopped(main)

        assertTrue(fake.calls.contains("appBackgrounded"))
    }

    @Test
    fun anExpectationEndsWhenTheWindowDidNotStartOrOnAnyLock() {
        val main = Robolectric.buildActivity(MainActivity::class.java).get()

        app.lifecycleCallbacks.onActivityStarted(main)
        app.expectForeignActivity()
        app.stopExpectingForeignActivity()
        app.lifecycleCallbacks.onActivityStopped(main)
        assertEquals(1, fake.calls.count { it == "appBackgrounded" })

        app.lifecycleCallbacks.onActivityStarted(main)
        app.expectForeignActivity()
        fake.rustLocked()
        app.lifecycleCallbacks.onActivityStopped(main)
        assertEquals(2, fake.calls.count { it == "appBackgrounded" })
    }

    @Test
    fun screenOffStillLocksWhileAForeignActivityCoversTheApp() {
        val main = Robolectric.buildActivity(MainActivity::class.java).get()
        app.lifecycleCallbacks.onActivityStarted(main)
        app.expectForeignActivity()
        app.lifecycleCallbacks.onActivityStopped(main)

        app.sendBroadcast(Intent(Intent.ACTION_SCREEN_OFF).setPackage(app.packageName))
        idleMainLooper()

        assertTrue(fake.calls.contains("osLocked"))
    }

    @Test
    fun startAndResumeHaveRustCheckItsDeadline() {
        val sheet = Robolectric.buildActivity(SheetStandInActivity::class.java).get()

        app.lifecycleCallbacks.onActivityStarted(sheet)
        app.lifecycleCallbacks.onActivityResumed(sheet)

        assertEquals(listOf("checkSession", "checkSession"), fake.calls.toList())
        // The lock, when Rust decides one, arrives through the listener.
        assertFalse(app.checkAutoLockDeadline())
    }

    @Test
    fun theWakeUpAlarmFollowsRustsNextWake() {
        fake.nextWakeMillis = 7_000_000L

        app.checkSessionDeadline()

        val alarm = alarms().peekNextScheduledAlarm()
        assertNotNull(alarm)
        assertEquals(AlarmManager.ELAPSED_REALTIME_WAKEUP, alarm!!.type)
        assertEquals(7_000_000L, alarm.triggerAtMs)
        assertTrue(alarm.isAllowWhileIdle)

        fake.nextWakeMillis = null
        app.checkSessionDeadline()
        assertNull(alarms().peekNextScheduledAlarm())
    }

    @Test
    fun anUnlockReArmsTheAlarmFromRust() {
        fake.nextWakeMillis = 9_000_000L

        app.onUnlocked()

        assertTrue(fake.calls.contains("checkSession"))
        assertEquals(9_000_000L, alarms().peekNextScheduledAlarm()!!.triggerAtMs)
    }

    @Test
    fun theAutoLockAlarmAsksRustForTheSessionState() {
        fake.nextWakeMillis = 11_000_000L
        val intent = Intent(app, AutoLockReceiver::class.java).setAction(AutoLockReceiver.ACTION_AUTO_LOCK)

        AutoLockReceiver().onReceive(app, intent)

        assertEquals(listOf("checkSession"), fake.calls.toList())
        assertEquals(11_000_000L, alarms().peekNextScheduledAlarm()!!.triggerAtMs)
    }

    @Test
    fun theRootCanWaitForTheReportedEventsToReachRust() {
        kotlinx.coroutines.runBlocking { app.awaitSessionEvents() }

        assertEquals(listOf("awaitSessionEvents"), fake.calls.toList())
    }

    @Test
    fun theClipboardAlarmHasRustExpireTheClip() {
        // Rust's record of the clip survives process death; the alarm only
        // carries the copy time, and Rust decides through the sink.
        val intent = Intent(app, AutoLockReceiver::class.java)
            .setAction(AutoLockReceiver.ACTION_CLEAR_CLIPBOARD)
            .putExtra("academy.rawkode.dern.extra.COPIED_WALL_TIME_MS", 1L)

        AutoLockReceiver().onReceive(app, intent)

        assertEquals(listOf("expireClipboard"), fake.calls.toList())
    }

    private fun alarms() = shadowOf(app.getSystemService(AlarmManager::class.java))

    private fun idleMainLooper() {
        shadowOf(Looper.getMainLooper()).idle()
    }
}
