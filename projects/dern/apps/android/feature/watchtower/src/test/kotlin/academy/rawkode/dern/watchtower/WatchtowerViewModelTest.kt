package academy.rawkode.dern.watchtower

import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.data.DernFailure
import android.os.Looper
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf

/** The Watchtower view model over a fake of Rust's audit. */
@RunWith(AndroidJUnit4::class)
class WatchtowerViewModelTest {
    private val lock = FakeLockController()

    private fun idle() = shadowOf(Looper.getMainLooper()).idle()

    private fun viewModel(audits: FakeWatchtowerAudits) = WatchtowerViewModel(audits, lock).also { idle() }

    private fun WatchtowerViewModel.send(event: WatchtowerEvent) {
        onEvent(event)
        idle()
    }

    @Test
    fun theBreachCheckFollowsRustsDefaultOffAndRunsNoAuditOnItsOwn() {
        val audits = FakeWatchtowerAudits(listOf(finding("weak")))

        val viewModel = viewModel(audits)

        assertEquals(false, viewModel.state.value.breachCheckEnabled)
        assertNull(viewModel.state.value.report)
        assertEquals(listOf("breachCheckEnabled"), audits.calls)
    }

    @Test
    fun theBreachCheckChoiceGoesToRustAndIsRemembered() {
        val audits = FakeWatchtowerAudits(emptyList())
        val first = viewModel(audits)

        first.send(WatchtowerEvent.SetBreachCheck(true))

        assertEquals(true, audits.storedChoice)
        assertEquals(true, first.state.value.breachCheckEnabled)
        // A new screen (after a lock, or another day) reads the sealed choice.
        assertEquals(true, viewModel(audits).state.value.breachCheckEnabled)

        first.send(WatchtowerEvent.SetBreachCheck(false))
        assertEquals(false, audits.storedChoice)
        assertEquals(false, viewModel(audits).state.value.breachCheckEnabled)
    }

    @Test
    fun theAuditTakesTheIncludeArchivedOptionAndNoBreachFlag() {
        val audits = FakeWatchtowerAudits(listOf(finding("weak")))
        val viewModel = viewModel(audits)

        viewModel.send(WatchtowerEvent.Run)
        viewModel.send(WatchtowerEvent.SetIncludeArchived(true))
        viewModel.send(WatchtowerEvent.Run)

        assertEquals(
            listOf("breachCheckEnabled", "run:includeArchived=false", "run:includeArchived=true"),
            audits.calls,
        )
        assertEquals(1, viewModel.state.value.report?.findings?.size)
        assertFalse(viewModel.state.value.running)
    }

    @Test
    fun dismissingAndRestoringReRunTheAudit() {
        val audits = FakeWatchtowerAudits(listOf(finding("weak"), finding("reused")))
        val viewModel = viewModel(audits)
        viewModel.send(WatchtowerEvent.Run)
        audits.calls.clear()

        viewModel.send(WatchtowerEvent.Dismiss("weak", dismiss = true))

        assertEquals(listOf("dismiss:weak:true", "run:includeArchived=false"), audits.calls)
        assertEquals(listOf("reused"), viewModel.state.value.report?.findings?.map { it.dismissalId })
        assertEquals(listOf("weak"), viewModel.state.value.report?.dismissedFindings?.map { it.dismissalId })

        audits.calls.clear()
        viewModel.send(WatchtowerEvent.ShowDismissed(true))
        viewModel.send(WatchtowerEvent.Dismiss("weak", dismiss = false))

        assertEquals(listOf("dismiss:weak:false", "run:includeArchived=false"), audits.calls)
        assertEquals(setOf("weak", "reused"), viewModel.state.value.report?.findings?.map { it.dismissalId }?.toSet())
    }

    @Test
    fun theFindingsAreGroupedByRemedyAndTheUrgentOnesComeFirst() {
        val shared = finding("a", "high").copy(category = "reusedPassword", reuseGroup = "one")
        val audits = FakeWatchtowerAudits(
            listOf(
                finding("later", "low").copy(category = "passkeyAvailable"),
                shared,
                shared.copy(dismissalId = "b"),
                shared.copy(dismissalId = "c", reuseGroup = "two"),
            ),
        )
        val viewModel = viewModel(audits)

        viewModel.send(WatchtowerEvent.Run)

        val groups = viewModel.state.value.shownGroups
        assertEquals(
            listOf(listOf("a", "b"), listOf("c"), listOf("later")),
            groups.map { group -> group.findings.map { it.dismissalId } },
        )
        assertEquals(listOf(true, true, false), groups.map { it.urgent })
        assertEquals("Two logins share a password", groups.first().title)
    }

    @Test
    fun aLockDropsTheReportAndRefusesEvents() {
        val audits = FakeWatchtowerAudits(listOf(finding("weak")))
        val viewModel = viewModel(audits)
        viewModel.send(WatchtowerEvent.Run)
        assertTrue(viewModel.state.value.report != null)

        lock.lockNow(LockReason.EXPLICIT)
        idle()

        assertEquals(WatchtowerUiState(), viewModel.state.value)
        audits.calls.clear()
        viewModel.send(WatchtowerEvent.Run)
        assertEquals(emptyList<String>(), audits.calls)
    }

    @Test
    fun aFailureShowsItsUserSafeText() {
        val audits = FakeWatchtowerAudits(emptyList())
        val viewModel = viewModel(audits)
        audits.failure = DernFailure.Failed("The vaults could not be read.")

        viewModel.send(WatchtowerEvent.Run)

        assertEquals("The vaults could not be read.", viewModel.state.value.error)
        assertFalse(viewModel.state.value.running)
        viewModel.send(WatchtowerEvent.ErrorShown)
        assertNull(viewModel.state.value.error)
    }
}
