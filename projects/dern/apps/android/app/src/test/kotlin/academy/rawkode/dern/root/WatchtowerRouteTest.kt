package academy.rawkode.dern.root

import academy.rawkode.dern.core.WatchtowerFindingInfo
import academy.rawkode.dern.core.WatchtowerReportInfo
import academy.rawkode.dern.core.WatchtowerSummaryInfo
import academy.rawkode.dern.data.WatchtowerAudits
import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.ui.secure.SessionActivity
import academy.rawkode.dern.watchtower.WatchtowerTags
import academy.rawkode.dern.watchtower.WatchtowerTexts
import androidx.compose.material3.Text
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config

private const val VAULT = "at://did:plc:first/academy.rawkode.dern.vault/personal"
private const val FAKE_ITEM_ENTRY = "fake-item-entry"

/** One weak-password finding about the item `bank`. */
private class OneFindingAudits : WatchtowerAudits {
    val calls = mutableListOf<String>()

    override suspend fun watchtowerBreachCheckEnabled(): Boolean = false.also { calls += "breachCheckEnabled" }

    override suspend fun setWatchtowerBreachCheckEnabled(enabled: Boolean) {
        calls += "setBreachCheck:$enabled"
    }

    override suspend fun runWatchtower(includeArchived: Boolean): WatchtowerReportInfo {
        calls += "run"
        return WatchtowerReportInfo(
            auditedAt = 1_700_000_000uL,
            summary = WatchtowerSummaryInfo(
                90u, 1u, 1u, 0u, true, 1u, 0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u,
            ),
            findings = listOf(
                WatchtowerFindingInfo(
                    dismissalId = "weak", category = "weakPassword", severity = "high",
                    title = "Weak password", detail = "Easy to guess.", recommendation = "Generate a new one.",
                    vault = VAULT, vaultName = "Personal", itemId = "bank", itemName = "Bank", itemKind = "#Login",
                    subjectDid = null, serviceDomain = null, documentationUrl = null, breachCount = null,
                    expiresAt = null, reuseGroup = null, relatedItems = emptyList(),
                ),
            ),
            dismissedFindings = emptyList(),
            warnings = emptyList(),
        )
    }

    override suspend fun dismissWatchtowerAlert(dismissalId: String, dismiss: Boolean) {
        calls += "dismiss:$dismissalId:$dismiss"
    }
}

/** The Watchtower screen inside the unlocked graph: its routes and its session scope. */
@RunWith(AndroidJUnit4::class)
@Config(application = TestRootApplication::class)
class WatchtowerRouteTest {
    @get:Rule
    val compose = createComposeRule()

    private fun show(session: SessionHolder, audits: WatchtowerAudits?) {
        val dependencies = object : RootDependencies by FakeRootDependencies() {
            override val watchtowerAudits = audits
        }
        compose.setContent {
            DernRoot(
                state = RootUiState(Root.Unlocked(session), 0),
                lockEpoch = 0,
                windowShielded = false,
                captureAllowed = false,
                sessionActivity = SessionActivity.None,
                onLock = {},
                // The item detail screen is not built yet: a fake entry
                // stands in for it, every other route is the app's.
                routeContent = { route, routeSession ->
                    if (route is DernRoute.Item) {
                        Text("Item ${route.itemId}", Modifier.testTag(FAKE_ITEM_ENTRY))
                    } else {
                        FeatureRouteScreen(route, routeSession, dependencies)
                    }
                },
            )
        }
    }

    @Test
    fun openItemPushesTheItemRouteWithinTheSessionGraph() {
        val session = SessionHolder(0, "did:plc:first")
        val audits = OneFindingAudits()
        show(session, audits)

        compose.runOnIdle { session.selectTab(DernRoute.Watchtower) }
        compose.onNodeWithTag(WatchtowerTags.RUN).performClick()
        compose.waitForIdle()
        compose.onNodeWithTag(WatchtowerTags.SCREEN).performScrollToNode(hasText(WatchtowerTexts.CHANGE))
        compose.onNodeWithText(WatchtowerTexts.CHANGE).performClick()
        compose.waitForIdle()

        assertEquals(listOf(DernRoute.Watchtower, DernRoute.Item(VAULT, "bank")), session.backStack.toList())
        compose.onNodeWithTag(FAKE_ITEM_ENTRY).assertExists()
        compose.onNodeWithText("Item bank").assertExists()

        // Back returns to the audit, whose report the route's store kept.
        compose.runOnIdle { assertTrue(session.back()) }
        compose.onNodeWithTag(WatchtowerTags.SCORE).assertExists()
        assertEquals(listOf("breachCheckEnabled", "run"), audits.calls)

        // Ending the session empties the graph.
        compose.runOnIdle { session.end() }
        compose.onNodeWithTag(WatchtowerTags.SCREEN).assertDoesNotExist()
        assertEquals(emptyList<DernRoute>(), session.backStack.toList())
    }

    @Test
    fun theReportStaysWhileAnotherTabIsOpenAndItsTabSaysSo() {
        val session = SessionHolder(0, "did:plc:first")
        val audits = OneFindingAudits()
        show(session, audits)
        compose.runOnIdle { session.selectTab(DernRoute.Watchtower) }
        compose.onNodeWithContentDescription(URGENT_TAB_LABEL, useUnmergedTree = true).assertDoesNotExist()
        compose.onNodeWithTag(WatchtowerTags.RUN).performClick()
        compose.waitForIdle()

        compose.runOnIdle { session.selectTab(DernRoute.Settings) }
        compose.onNodeWithTag(WatchtowerTags.SCREEN).assertDoesNotExist()
        compose.onNodeWithContentDescription(URGENT_TAB_LABEL, useUnmergedTree = true).assertExists()

        compose.runOnIdle { session.selectTab(DernRoute.Watchtower) }
        compose.onNodeWithTag(WatchtowerTags.SCORE).assertExists()
        compose.onNodeWithContentDescription(URGENT_TAB_LABEL, useUnmergedTree = true).assertDoesNotExist()
        assertEquals(listOf("breachCheckEnabled", "run"), audits.calls)
    }

    @Test
    fun withoutTheAuditTheWatchtowerTabShowsItsPlaceholder() {
        val session = SessionHolder(0, "did:plc:first")
        show(session, audits = null)

        compose.runOnIdle { session.selectTab(DernRoute.Watchtower) }

        compose.onNodeWithText("Weak, reused and exposed passwords appear here.").assertExists()
        compose.onNodeWithTag(WatchtowerTags.SCREEN).assertDoesNotExist()
    }
}
