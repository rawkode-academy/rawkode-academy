package academy.rawkode.dern.watchtower

import android.Manifest
import android.app.Application
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf

/** The Watchtower screen over a fake of Rust's audit. */
@RunWith(AndroidJUnit4::class)
class WatchtowerScreenTest {
    @get:Rule
    val compose = createComposeRule()

    @Before
    fun allowDernSheets() {
        // They hide other apps' overlays; Robolectric grants nothing.
        shadowOf(ApplicationProvider.getApplicationContext<Application>())
            .grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
    }

    private val opened = mutableListOf<Pair<String, String>>()

    private fun show(audits: FakeWatchtowerAudits) {
        compose.setContent {
            WatchtowerRoute(audits, FakeLockController()) { vault, item -> opened += vault to item }
        }
    }

    private fun scrollTo(text: String) {
        compose.onNodeWithTag(WatchtowerTags.SCREEN).performScrollToNode(hasText(text))
    }

    /** The part of the list with [tag], scrolled to. */
    private fun option(tag: String): SemanticsNodeInteraction {
        compose.onNodeWithTag(WatchtowerTags.SCREEN).performScrollToNode(hasTestTag(tag))
        return compose.onNodeWithTag(tag)
    }

    @Test
    fun theBreachCheckIsOffByDefaultAndShowsWhatItSends() {
        val audits = FakeWatchtowerAudits(emptyList())
        show(audits)

        option(WatchtowerTags.BREACH_CHECK).assertIsOff()
        compose.onNodeWithText(BREACH_CHECK_DISCLOSURE).assertExists()
        assertEquals(true, BREACH_CHECK_DISCLOSURE.contains("first 5 characters"))
        assertEquals(true, BREACH_CHECK_DISCLOSURE.contains("IP address"))

        option(WatchtowerTags.BREACH_CHECK).performClick()
        compose.waitForIdle()

        option(WatchtowerTags.BREACH_CHECK).assertIsOn()
        assertEquals(true, audits.storedChoice)
    }

    @Test
    fun aRememberedChoiceShowsOn() {
        val audits = FakeWatchtowerAudits(emptyList()).apply { storedChoice = true }
        show(audits)

        option(WatchtowerTags.BREACH_CHECK).assertIsOn()
    }

    @Test
    fun includeArchivedReachesTheAudit() {
        val audits = FakeWatchtowerAudits(emptyList())
        show(audits)

        option(WatchtowerTags.INCLUDE_ARCHIVED).performClick()
        option(WatchtowerTags.RUN).performClick()
        compose.waitForIdle()

        assertEquals("run:includeArchived=true", audits.calls.last())
        option(WatchtowerTags.SCORE).assertExists()
    }

    @Test
    fun openItemHandsOverTheFindingsItem() {
        val audits = FakeWatchtowerAudits(listOf(finding("weak"), finding("session", item = null)))
        show(audits)
        option(WatchtowerTags.RUN).performClick()
        compose.waitForIdle()
        scrollTo(WatchtowerTexts.CHANGE)

        // The finding about no item offers no way to one.
        compose.onNodeWithText(WatchtowerTexts.CHANGE).performClick()

        assertEquals(listOf(VAULT to "bank"), opened)
    }

    @Test
    fun dismissingReRunsTheAuditAndRestoreBringsItBack() {
        val audits = FakeWatchtowerAudits(listOf(finding("weak")))
        show(audits)
        option(WatchtowerTags.RUN).performClick()
        compose.waitForIdle()
        audits.calls.clear()

        option(WatchtowerTags.finding("weak")).assertExists()
        compose.onNodeWithContentDescription(WatchtowerTexts.more("Bank")).performClick()
        compose.onNodeWithText(WatchtowerTexts.DISMISS).performClick()
        compose.waitForIdle()

        assertEquals(listOf("dismiss:weak:true", "run:includeArchived=false"), audits.calls)
        compose.onNodeWithTag(WatchtowerTags.finding("weak")).assertDoesNotExist()
        compose.onNodeWithContentDescription(WatchtowerTexts.ACTIONS).performClick()
        compose.onNodeWithText("${WatchtowerTexts.DISMISSED} (1)").performClick()
        compose.waitForIdle()
        scrollTo(WatchtowerTexts.RESTORE)
        audits.calls.clear()
        compose.onNodeWithText(WatchtowerTexts.RESTORE).performClick()
        compose.waitForIdle()

        assertEquals(listOf("dismiss:weak:false", "run:includeArchived=false"), audits.calls)
        compose.onNodeWithText(WatchtowerTexts.NOTHING_DISMISSED).assertExists()
    }

    @Test
    fun whatCanWaitIsFoldedUntilItIsAskedFor() {
        val later = finding("two-factor", severity = "medium").copy(category = "missingTwoFactor")
        show(FakeWatchtowerAudits(listOf(finding("weak"), later)))
        option(WatchtowerTags.RUN).performClick()
        compose.waitForIdle()

        compose.onNodeWithText("1 to fix first").assertExists()
        compose.onNodeWithTag(WatchtowerTags.finding("two-factor")).assertDoesNotExist()
        scrollTo("Could use two-factor")
        compose.onNodeWithText("Could use two-factor").performClick()
        compose.waitForIdle()

        option(WatchtowerTags.finding("two-factor")).assertExists()
    }

    @Test
    fun afterACheckTheChoicesAreInTheMenu() {
        show(FakeWatchtowerAudits(emptyList()))
        option(WatchtowerTags.RUN).performClick()
        compose.waitForIdle()
        compose.onNodeWithTag(WatchtowerTags.BREACH_CHECK).assertDoesNotExist()

        compose.onNodeWithContentDescription(WatchtowerTexts.ACTIONS).performClick()
        compose.onNodeWithText(WatchtowerTexts.WHAT_TO_CHECK).performClick()
        compose.waitForIdle()

        compose.onNodeWithTag(WatchtowerTags.BREACH_CHECK).assertIsOff()
        compose.onNodeWithText(BREACH_CHECK_DISCLOSURE).assertExists()
    }
}
