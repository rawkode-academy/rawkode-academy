package academy.rawkode.dern

import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.feature.lock.LockTags
import academy.rawkode.dern.root.FakeUnlockSource
import academy.rawkode.dern.ui.text.DernSecretEditText
import android.view.inputmethod.EditorInfo
import academy.rawkode.dern.root.FakeRootDependencies
import academy.rawkode.dern.root.LOCK_ACTION_LABEL
import academy.rawkode.dern.root.ProbeViewModel
import academy.rawkode.dern.root.Root
import academy.rawkode.dern.root.RootTags
import academy.rawkode.dern.root.RootViewModel
import academy.rawkode.dern.root.TestRootApplication
import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.ui.secure.PRIVACY_SHIELD_LABEL
import android.Manifest
import android.accessibilityservice.AccessibilityServiceInfo
import android.os.Bundle
import android.os.Looper
import android.os.SystemClock
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityManager
import android.view.accessibility.AccessibilityNodeProvider
import android.view.accessibility.AccessibilityRecord
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getAllSemanticsNodes
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowLooper
import java.util.concurrent.TimeUnit

/**
 * MainActivity hardens its window, shields it when it is not in front,
 * and keeps the unlocked session in the root: across rotation, not across
 * a lock, an account switch or process death.
 */
@RunWith(AndroidJUnit4::class)
@Config(application = TestRootApplication::class)
class MainActivityTest {
    @get:Rule
    val compose = createEmptyComposeRule()

    private lateinit var application: TestRootApplication
    private lateinit var dependencies: FakeRootDependencies

    @Before
    fun setUp() {
        application = ApplicationProvider.getApplicationContext()
        dependencies = FakeRootDependencies()
        application.dependencies = dependencies
        // The merged manifest declares it (from :platform); Robolectric grants nothing itself.
        shadowOf(application).grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
    }

    private fun launch(status: DeviceStatus): ActivityScenario<MainActivity> {
        dependencies.rootSource.status = status
        return ActivityScenario.launch(MainActivity::class.java).also { idle() }
    }

    private fun idle() {
        shadowOf(Looper.getMainLooper()).idle()
        compose.waitForIdle()
    }

    private fun ActivityScenario<MainActivity>.root(): RootViewModel {
        var root: RootViewModel? = null
        onActivity { root = ViewModelProvider(it)[RootViewModel::class.java] }
        return root!!
    }

    private fun ActivityScenario<MainActivity>.activity(): MainActivity {
        var activity: MainActivity? = null
        onActivity { activity = it }
        return activity!!
    }

    private fun shieldShown() = compose.onNodeWithContentDescription(PRIVACY_SHIELD_LABEL).isDisplayedSafely()

    private fun androidx.compose.ui.test.SemanticsNodeInteraction.isDisplayedSafely(): Boolean =
        runCatching { assertExists() }.isSuccess

    private fun lockScreenShown() = compose.onNodeWithTag(RootTags.LOCK_SCREEN).isDisplayedSafely()

    private fun unlockedShown() = compose.onNodeWithTag(RootTags.UNLOCKED).isDisplayedSafely()

    // ── Window hardening ────────────────────────────────────────────────────

    @Test
    fun theWindowIsHardened() {
        val scenario = launch(DeviceStatus.LOCKED)
        val activity = scenario.activity()
        val window = activity.window
        val attributes = window.attributes

        assertTrue("FLAG_SECURE", attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0)
        assertTrue("other apps' overlays hidden", hidesOverlays(attributes))
        val decor = window.decorView
        val content = activity.findViewById<ViewGroup>(android.R.id.content)
        val composeView = content.getChildAt(0)
        for (view in listOf(decor, content, composeView)) {
            assertTrue("$view drops obscured touches", view.filterTouchesWhenObscured)
            assertEquals(
                "$view keeps itself out of autofill",
                View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS,
                view.importantForAutofill,
            )
        }
    }

    /**
     * Compose reports its semantics tree as virtual nodes of one host view.
     * Their node infos carry only Compose's own `isSensitiveData` (the lock
     * screen's comes back unflagged): the framework gates them by the host
     * view's flag (a sensitive root is withheld from services that are not
     * accessibility tools). Compose also sends their events itself and sets
     * the event's flag from the node alone, so hardenView marks every event
     * on its way up; without that, each of these events reached any service.
     */
    @Test
    @Config(sdk = [34, 35])
    fun onlyAccessibilityToolsMayReadTheWindow() {
        // Compose sends virtual-node events only while a service explores by touch.
        val accessibility = application.getSystemService(AccessibilityManager::class.java)
        shadowOf(accessibility).setEnabled(true)
        shadowOf(accessibility).setTouchExplorationEnabled(true)
        shadowOf(accessibility).setEnabledAccessibilityServiceList(listOf(AccessibilityServiceInfo()))
        val activity = launch(DeviceStatus.LOCKED).activity()
        val composeView = activity.findViewById<ViewGroup>(android.R.id.content).getChildAt(0) as ViewGroup

        assertTrue(activity.window.decorView.isAccessibilityDataSensitive)
        assertTrue(composeView.isAccessibilityDataSensitive)
        assertTrue(composeView.createAccessibilityNodeInfo().isAccessibilityDataSensitive)

        val host = composeView.getChildAt(0)
        assertTrue("the virtual nodes' host", host.isAccessibilityDataSensitive)
        val lockScreen = (host as RootForTest).semanticsOwner.getAllSemanticsNodes(mergingEnabled = false)
            .single { it.config.getOrNull(SemanticsProperties.TestTag) == RootTags.LOCK_SCREEN }
        assertNotNull(
            "the lock screen is a virtual node of the host",
            host.accessibilityNodeProvider?.createAccessibilityNodeInfo(lockScreen.id),
        )

        val events = shadowOf(accessibility).sentAccessibilityEvents
        assertTrue("Compose sent events for its virtual nodes", events.any { virtualSourceOf(it) != null })
        for (event in events) {
            assertTrue("$event is for accessibility tools only", event.isAccessibilityDataSensitive)
        }
    }

    /** The virtual descendant an event came from, or `null` when it came from a view itself. */
    private fun virtualSourceOf(event: AccessibilityEvent): Int? {
        val sourceNodeId = AccessibilityRecord::class.java.getMethod("getSourceNodeId").invoke(event) as Long
        val virtualDescendant = (sourceNodeId ushr 32).toInt()
        return virtualDescendant.takeIf { it != AccessibilityNodeProvider.HOST_VIEW_ID && it != -1 }
    }

    @Test
    fun theScreenshotOptInAppliesOnlyWhileResumedAndUntilTheNextLock() {
        val scenario = launch(DeviceStatus.UNLOCKED)
        val window = scenario.activity().window
        fun secure() = window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0

        dependencies.lockController.allowScreenCapture(true)
        idle()
        assertFalse("the opt-in lifts FLAG_SECURE", secure())

        scenario.moveToState(Lifecycle.State.STARTED)
        idle()
        assertTrue("pausing puts FLAG_SECURE back", secure())

        scenario.moveToState(Lifecycle.State.RESUMED)
        idle()
        assertFalse(secure())

        dependencies.lockController.bump()
        idle()
        assertTrue("a lock resets the opt-in", secure())
    }

    // ── Privacy shield ──────────────────────────────────────────────────────

    @Test
    fun theShieldShowsOnPauseAndHidesOnResume() {
        val scenario = launch(DeviceStatus.LOCKED)
        assertFalse(shieldShown())
        assertTrue(lockScreenShown())

        // The Compose test rule only sees resumed activities, so the paused
        // window's semantics are read from its Compose root directly.
        scenario.moveToState(Lifecycle.State.STARTED)
        val paused = semantics(scenario.activity())
        assertTrue("paused: shielded", PRIVACY_SHIELD_LABEL in paused)
        assertFalse("the content is hidden from accessibility too", RootTags.LOCK_SCREEN in paused)

        scenario.moveToState(Lifecycle.State.RESUMED)
        idle()
        assertFalse(shieldShown())
        assertTrue(lockScreenShown())
    }

    /**
     * The content descriptions and test tags of [activity]'s Compose root
     * after the next frames, in the merged tree accessibility services see.
     */
    private fun semantics(activity: MainActivity): Set<String> {
        // Robolectric resets the main looper between classes, which can drop
        // Compose's pending notification and leave it marked as sent.
        Snapshot.sendApplyNotifications()
        ShadowLooper.idleMainLooper(100, TimeUnit.MILLISECONDS)
        compose.mainClock.advanceTimeBy(100)
        val content = activity.findViewById<ViewGroup>(android.R.id.content).getChildAt(0) as ViewGroup
        val root = content.getChildAt(0) as RootForTest
        return root.semanticsOwner.getAllSemanticsNodes(mergingEnabled = true).flatMap { node ->
            node.config.getOrNull(SemanticsProperties.ContentDescription).orEmpty() +
                listOfNotNull(node.config.getOrNull(SemanticsProperties.TestTag))
        }.toSet()
    }

    @Test
    fun theShieldShowsWhileAnotherWindowHasTheFocus() {
        val scenario = launch(DeviceStatus.LOCKED)

        scenario.onActivity { it.onTopResumedActivityChanged(false) }
        idle()
        assertTrue(shieldShown())

        scenario.onActivity { it.onTopResumedActivityChanged(true) }
        idle()
        assertFalse(shieldShown())
    }

    // ── Session lifetime ────────────────────────────────────────────────────

    @Test
    fun aLockWhileStoppedClearsTheSessionBeforeTheNextStart() {
        val scenario = launch(DeviceStatus.UNLOCKED)
        assertTrue(unlockedShown())
        val root = scenario.root()
        val session = root.session!!
        session.open(DernRoute.Settings)
        val probe = ProbeViewModel.of(session)

        scenario.moveToState(Lifecycle.State.CREATED)
        dependencies.rootSource.status = DeviceStatus.LOCKED
        dependencies.lockController.bump()
        shadowOf(Looper.getMainLooper()).idle()

        assertEquals(Lifecycle.State.CREATED, scenario.state)
        assertTrue("the session's ViewModels are cleared while stopped", probe.cleared)
        assertTrue("the back stack is empty while stopped", session.backStack.isEmpty())
        assertNull(root.session)
        assertEquals(Root.Locked, root.state.value.root)

        scenario.moveToState(Lifecycle.State.RESUMED)
        idle()
        assertTrue("the first frame shows the lock screen", lockScreenShown())
        assertFalse(unlockedShown())
        assertFalse(shieldShown())
    }

    @Test
    fun rotationKeepsTheSessionStoreAndBackStack() {
        val scenario = launch(DeviceStatus.UNLOCKED)
        val root = scenario.root()
        val session = root.session!!
        session.open(DernRoute.Settings)
        val probe = ProbeViewModel.of(session)
        val before = scenario.activity()

        scenario.recreate()
        idle()

        assertNotSame("the activity was recreated", before, scenario.activity())
        assertSame(root, scenario.root())
        assertSame(session, root.session)
        assertEquals(listOf(DernRoute.Vaults, DernRoute.Settings), session.backStack.toList())
        assertFalse(probe.cleared)
        compose.onNodeWithText("Account, security and appearance settings appear here.").assertExists()
    }

    @Test
    fun theLockButtonLocksAndClearsTheSession() {
        val scenario = launch(DeviceStatus.UNLOCKED)
        val root = scenario.root()
        val probe = ProbeViewModel.of(root.session!!)
        dependencies.rootSource.status = DeviceStatus.LOCKED

        compose.onNodeWithContentDescription(LOCK_ACTION_LABEL).performClick()
        idle()

        assertEquals(listOf(LockReason.EXPLICIT), dependencies.lockController.lockReasons)
        assertTrue(probe.cleared)
        assertTrue(lockScreenShown())
    }

    // ── Lock screen ─────────────────────────────────────────────────────────

    private fun passphraseField(activity: MainActivity): DernSecretEditText {
        val found = mutableListOf<DernSecretEditText>()
        fun walk(view: View) {
            if (view is DernSecretEditText) found += view
            if (view is ViewGroup) for (index in 0 until view.childCount) walk(view.getChildAt(index))
        }
        walk(activity.window.decorView)
        return found.single()
    }

    @Test
    fun aSuccessfulUnlockStartsANewSessionHolder() {
        val scenario = launch(DeviceStatus.UNLOCKED)
        val root = scenario.root()
        val before = root.session!!
        val probe = ProbeViewModel.of(before)
        dependencies.rootSource.status = DeviceStatus.LOCKED
        dependencies.lockController.lockNow(LockReason.EXPLICIT)
        idle()
        assertTrue(lockScreenShown())
        assertFalse(before.isActive)
        assertTrue(probe.cleared)

        val activity = scenario.activity()
        val field = passphraseField(activity)
        compose.runOnIdle { field.onCreateInputConnection(EditorInfo())!!.commitText("correct horse", 1) }
        compose.onNodeWithTag(LockTags.UNLOCK).performClick()
        idle()

        assertEquals(listOf(UnlockMethod.PASSPHRASE), dependencies.unlockSource.unlocks)
        assertTrue(unlockedShown())
        val after = root.session!!
        assertNotSame("a new holder, not the locked one", before, after)
        assertTrue(after.isActive)
        assertFalse("nothing of the old session's ViewModels comes back", ProbeViewModel.of(after).cleared)
        assertEquals(listOf<DernRoute>(DernRoute.Vaults), after.backStack.toList())
    }

    @Test
    fun aWrongPassphraseStaysOnTheLockScreenWithRustsMessage() {
        val scenario = launch(DeviceStatus.LOCKED)
        val field = passphraseField(scenario.activity())
        compose.runOnIdle { field.onCreateInputConnection(EditorInfo())!!.commitText("wrong", 1) }

        compose.onNodeWithTag(LockTags.UNLOCK).performClick()
        idle()

        assertTrue(lockScreenShown())
        compose.onNodeWithText(FakeUnlockSource.WRONG_PASSPHRASE_TEXT).assertExists()
        assertEquals(0, field.text.length)
        assertNull(scenario.root().session)
    }

    @Test
    fun aDeviceKeyUnlockOpensTheUnlockedGraph() {
        dependencies.unlockSource.method = UnlockMethod.DEVICE_KEY
        val scenario = launch(DeviceStatus.LOCKED)

        compose.onNodeWithTag(LockTags.DEVICE_KEY).performClick()
        idle()

        assertEquals(listOf(UnlockMethod.DEVICE_KEY), dependencies.unlockSource.unlocks)
        assertTrue(unlockedShown())
        assertTrue(scenario.root().session!!.isActive)
    }

    @Test
    fun anAccountSwitchClearsTheSession() {
        val scenario = launch(DeviceStatus.UNLOCKED)
        val root = scenario.root()
        val first = root.session!!
        first.open(DernRoute.Settings)
        val probe = ProbeViewModel.of(first)

        scenario.onActivity { root.switchAccount("did:plc:second") }
        idle()

        assertTrue(probe.cleared)
        assertTrue(first.backStack.isEmpty())
        assertEquals("did:plc:second", root.session!!.did)
        assertEquals(listOf<DernRoute>(DernRoute.Vaults), root.session!!.backStack.toList())
        assertTrue(unlockedShown())
    }

    @Test
    fun recreationAfterProcessDeathStartsAtTheLockScreen() {
        dependencies.rootSource.status = DeviceStatus.UNLOCKED
        val before = Robolectric.buildActivity(MainActivity::class.java).setup()
        idle()
        val beforeRoot = ViewModelProvider(before.get())[RootViewModel::class.java]
        beforeRoot.session!!.open(DernRoute.Settings)
        idle()
        val saved = Bundle()
        before.pause().stop().saveInstanceState(saved)
        before.destroy()

        // A new process: a new client, which starts locked.
        dependencies = FakeRootDependencies()
        application.dependencies = dependencies
        val after = Robolectric.buildActivity(MainActivity::class.java).setup(saved)
        idle()

        val root = ViewModelProvider(after.get())[RootViewModel::class.java]
        assertNotSame(beforeRoot, root)
        assertEquals(Root.Locked, root.state.value.root)
        assertNull(root.session)
        assertTrue(lockScreenShown())
        assertFalse("no route reached the saved state", saved.containsText("Settings"))
        after.pause().stop().destroy()
    }

    // ── Upkeep and activity ─────────────────────────────────────────────────

    @Test
    fun startAndResumeRunTheUpkeepAndDestroyStopsTheKeepAlive() {
        val scenario = launch(DeviceStatus.LOCKED)
        val activity = scenario.activity()
        assertEquals("start and resume", 2, dependencies.sessionUpkeep.foregrounds)
        assertSame(activity, dependencies.activityHost.require())

        scenario.moveToState(Lifecycle.State.CREATED)
        scenario.moveToState(Lifecycle.State.RESUMED)
        assertEquals(4, dependencies.sessionUpkeep.foregrounds)

        scenario.moveToState(Lifecycle.State.DESTROYED)
        assertEquals(1, dependencies.sessionUpkeep.destroyed)
        try {
            dependencies.activityHost.require()
            fail("the destroyed activity is still attached")
        } catch (_: Exception) {
        }
    }

    @Test
    fun keysCountAsActivity() {
        val scenario = launch(DeviceStatus.LOCKED)
        scenario.onActivity { it.dispatchKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_TAB)) }

        assertTrue(dependencies.activityReports > 0)
    }

    @Test
    fun touchesCountAsActivity() {
        val scenario = launch(DeviceStatus.LOCKED)
        val now = SystemClock.uptimeMillis()
        scenario.onActivity {
            val event = MotionEvent.obtain(now, now, MotionEvent.ACTION_DOWN, 10f, 10f, 0)
            it.dispatchTouchEvent(event)
            event.recycle()
        }

        assertTrue(dependencies.activityReports > 0)
    }

    private fun hidesOverlays(attributes: WindowManager.LayoutParams): Boolean {
        val privateFlags = WindowManager.LayoutParams::class.java.getField("privateFlags").getInt(attributes)
        val hide = WindowManager.LayoutParams::class.java
            .getField("SYSTEM_FLAG_HIDE_NON_SYSTEM_OVERLAY_WINDOWS").getInt(null)
        return privateFlags and hide != 0
    }

    private fun Bundle.containsText(text: String): Boolean = keySet().any { key ->
        @Suppress("DEPRECATION")
        val value = get(key)
        key.contains(text) || when (value) {
            is Bundle -> value.containsText(text)
            is CharSequence -> value.contains(text)
            else -> value?.toString()?.contains(text) == true
        }
    }
}
