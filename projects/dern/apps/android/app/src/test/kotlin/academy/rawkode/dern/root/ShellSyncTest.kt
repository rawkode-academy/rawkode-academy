package academy.rawkode.dern.root

import academy.rawkode.dern.core.OutboxFlushSummary
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.ui.navigation.DernTab
import android.os.Looper
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/**
 * The app bar's "Sync N" and Refresh: on every tab, as Flutter had them,
 * counts only, and nothing kept or applied across a lock.
 */
@RunWith(AndroidJUnit4::class)
@Config(application = TestRootApplication::class)
class ShellSyncTest {
    @get:Rule
    val compose = createComposeRule()

    private class FakeShellSync(var pending: Int = 0) : ShellSyncSource {
        override val lockEpoch = MutableStateFlow(0L)
        override val outboxChanges = MutableSharedFlow<Unit>(extraBufferCapacity = 1)
        val calls = mutableListOf<String>()
        var failure: DernFailure? = null
        var flushGate: CompletableDeferred<Unit>? = null

        override suspend fun pendingWriteCount(): Int = pending

        override suspend fun flushOutbox(): OutboxFlushSummary {
            calls += "flushOutbox"
            flushGate?.await()
            failure?.let { throw it }
            val synced = pending.toUInt()
            pending = 0
            return OutboxFlushSummary(synced, 0u, 0u, emptyList(), emptyList())
        }

        override suspend fun verifyVaults() {
            calls += "verifyVaults"
        }
    }

    private val owner = object : ViewModelStoreOwner {
        override val viewModelStore = ViewModelStore()
    }

    @After
    fun clear() = owner.viewModelStore.clear()

    private fun idle() = shadowOf(Looper.getMainLooper()).idle()

    private fun viewModel(source: ShellSyncSource): ShellSyncViewModel =
        ViewModelProvider.create(owner, ShellSyncViewModel.factory(source))[ShellSyncViewModel::class].also { idle() }

    @Test
    fun theCountComesFromTheOutboxAndFollowsItsChanges() {
        val source = FakeShellSync(pending = 2)
        val model = viewModel(source)
        assertEquals(2, model.state.value.pendingWrites)

        source.pending = 3
        source.outboxChanges.tryEmit(Unit)
        idle()

        assertEquals(3, model.state.value.pendingWrites)
    }

    @Test
    fun syncPublishesTheOutboxThenVerifiesAndReportsCountsOnly() {
        val source = FakeShellSync(pending = 2)
        val model = viewModel(source)
        val notices = mutableListOf<String>()
        val collecting = kotlinx.coroutines.MainScope().launchCollecting(model, notices)

        model.syncNow()
        idle()

        assertEquals(listOf("flushOutbox", "verifyVaults"), source.calls)
        assertEquals(0, model.state.value.pendingWrites)
        assertEquals(listOf("Synced 2 changes"), notices)
        collecting.cancel()
    }

    @Test
    fun refreshVerifiesWithoutPublishing() {
        val source = FakeShellSync(pending = 1)
        val model = viewModel(source)

        model.refresh()
        idle()

        assertEquals(listOf("verifyVaults"), source.calls)
        assertEquals(1, model.state.value.pendingWrites)
    }

    @Test
    fun aFailureIsShownAndTheCountStays() {
        val source = FakeShellSync(pending = 1).apply { failure = DernFailure.Failed("Offline.") }
        val model = viewModel(source)
        val notices = mutableListOf<String>()
        val collecting = kotlinx.coroutines.MainScope().launchCollecting(model, notices)

        model.syncNow()
        idle()

        assertEquals(listOf("Offline."), notices)
        assertEquals(1, model.state.value.pendingWrites)
        assertFalse(model.state.value.busy)
        collecting.cancel()
    }

    @Test
    fun aLockDropsTheCountAndAnAnswerAfterItIsIgnored() {
        val gate = CompletableDeferred<Unit>()
        val source = FakeShellSync(pending = 2).apply { flushGate = gate }
        val model = viewModel(source)
        val notices = mutableListOf<String>()
        val collecting = kotlinx.coroutines.MainScope().launchCollecting(model, notices)
        model.syncNow()
        idle()

        source.lockEpoch.value = 1L
        gate.complete(Unit)
        idle()

        assertEquals(ShellSyncUiState(), model.state.value)
        assertEquals(emptyList<String>(), notices)
        // Nothing runs in this session again.
        model.refresh()
        idle()
        assertEquals(listOf("flushOutbox"), source.calls)
        collecting.cancel()
    }

    @Test
    fun syncAndRefreshAreOnEveryTab() {
        val source = FakeShellSync(pending = 2)
        val session = SessionHolder(0, "did:plc:first")
        compose.setContent { UnlockedShell(session = session, onLock = {}, sync = source) }

        for (tab in DernTab.entries) {
            compose.runOnIdle { session.selectTab(tab.route) }
            compose.waitForIdle()
            compose.onNodeWithText(ShellSyncTexts.syncLabel(2)).assertExists()
            compose.onNodeWithContentDescription(ShellSyncTexts.REFRESH).assertExists()
        }

        compose.runOnIdle { session.selectTab(DernRoute.Settings) }
        compose.onNodeWithText(ShellSyncTexts.syncLabel(2)).performClick()
        compose.waitForIdle()

        assertEquals(listOf("flushOutbox", "verifyVaults"), source.calls)
        compose.onNodeWithText(ShellSyncTexts.syncLabel(2)).assertDoesNotExist()
        compose.onNodeWithContentDescription(ShellSyncTexts.REFRESH).assertExists()
    }

    @Test
    fun aNoticeStandsUnderTheScreenAndNeverOverItsBottomBar() {
        val session = SessionHolder(0, "did:plc:first")
        compose.setContent {
            UnlockedShell(session = session, onLock = {}, routeContent = { _, _ -> Box(Modifier.fillMaxSize().testTag("screen")) })
        }

        compose.runOnIdle { session.notice = "Saved" }
        compose.waitForIdle()

        val screen = compose.onNodeWithTag("screen").getBoundsInRoot()
        assertTrue(screen.bottom <= compose.onNodeWithText("Saved").getBoundsInRoot().top)
    }

    private fun kotlinx.coroutines.CoroutineScope.launchCollecting(model: ShellSyncViewModel, into: MutableList<String>) =
        launch(kotlinx.coroutines.Dispatchers.Main.immediate) { model.notices.collect { into += it } }
}
