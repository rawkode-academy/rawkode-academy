package academy.rawkode.dern.root

import academy.rawkode.dern.ui.secure.PRIVACY_SHIELD_LABEL
import academy.rawkode.dern.ui.secure.SessionActivity
import androidx.compose.material3.Text
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import academy.rawkode.dern.ui.navigation.DernRoute
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config

/** The root composable: which graph shows, when the shield covers it, and what it never saves. */
@RunWith(AndroidJUnit4::class)
@Config(application = TestRootApplication::class)
class RootContentTest {
    @get:Rule
    val compose = createComposeRule()

    private fun show(state: RootUiState, lockEpoch: Long, windowShielded: Boolean = false) {
        compose.setContent {
            DernRoot(
                state = state,
                lockEpoch = lockEpoch,
                windowShielded = windowShielded,
                captureAllowed = false,
                sessionActivity = SessionActivity.None,
                onLock = {},
            )
        }
    }

    @Test
    fun eachRootShowsItsGraph() {
        show(RootUiState(Root.NotSetUp, 0), lockEpoch = 0)
        compose.onNodeWithTag(RootTags.ONBOARDING).assertExists()
        compose.onNodeWithContentDescription(PRIVACY_SHIELD_LABEL).assertDoesNotExist()
    }

    @Test
    fun aDeviceNotSetUpShowsTheOnboardingGraphItIsGiven() {
        compose.setContent {
            DernRoot(
                state = RootUiState(Root.NotSetUp, 0),
                lockEpoch = 0,
                windowShielded = false,
                captureAllowed = false,
                sessionActivity = SessionActivity.None,
                onLock = {},
                onboarding = { Text("Onboarding graph") },
            )
        }
        compose.onNodeWithTag(RootTags.ONBOARDING).assertExists()
        compose.onNodeWithText("Onboarding graph").assertExists()
        compose.onNodeWithText("Welcome to Dern").assertDoesNotExist()
    }

    @Test
    fun theUnlockedGraphShowsTheSessionsTopRoute() {
        val session = SessionHolder(0, "did:plc:first")
        show(RootUiState(Root.Unlocked(session), 0), lockEpoch = 0)

        compose.onNodeWithTag(RootTags.UNLOCKED).assertExists()
        compose.onNodeWithText("Your vaults appear here.").assertExists()
        compose.onNodeWithText(SESSION_EXPIRED_TEXT).assertDoesNotExist()

        session.sessionExpired = true
        compose.waitForIdle()
        compose.onNodeWithText(SESSION_EXPIRED_TEXT).assertExists()
    }

    @Test
    fun thePasskeysRouteOpensOnTheSessionBackStack() {
        val session = SessionHolder(0, "did:plc:first")
        session.selectTab(DernRoute.Settings)
        val dependencies = FakeRootDependencies()
        compose.setContent {
            DernRoot(
                state = RootUiState(Root.Unlocked(session), 0),
                lockEpoch = 0,
                windowShielded = false,
                captureAllowed = false,
                sessionActivity = SessionActivity.None,
                onLock = {},
                routeContent = { route, holder -> FeatureRouteScreen(route, holder, dependencies) },
            )
        }

        // The settings hub's Passkeys entry pushes this route.
        compose.runOnIdle { session.open(DernRoute.Passkeys) }
        compose.waitForIdle()

        assertEquals(listOf(DernRoute.Settings, DernRoute.Passkeys), session.backStack.toList())
        // The test application supplies no passkeys service, so the route shows its placeholder.
        compose.onNodeWithText("Your passkeys appear here.").assertExists()
    }

    @Test
    fun aRootFromBeforeTheLatestLockIsShielded() {
        // The epoch moved on, the root has not caught up yet.
        show(RootUiState(Root.Unlocked(SessionHolder(0, "did:plc:first")), 0), lockEpoch = 1)

        compose.onNodeWithContentDescription(PRIVACY_SHIELD_LABEL).assertExists()
        compose.onNodeWithTag(RootTags.UNLOCKED).assertDoesNotExist()
    }

    @Test
    fun theRootIsShieldedUntilTheFirstStatus() {
        show(RootUiState(Root.Loading, 0), lockEpoch = 0)
        compose.onNodeWithContentDescription(PRIVACY_SHIELD_LABEL).assertExists()
    }

    @Test
    fun anEndedSessionDrawsNothing() {
        val session = SessionHolder(0, "did:plc:first").also { it.end() }
        show(RootUiState(Root.Unlocked(session), 0), lockEpoch = 0)
        compose.onNodeWithTag(RootTags.UNLOCKED).assertDoesNotExist()
    }

    @Test
    fun saveableStateInsideTheRootNeverReachesInstanceState() {
        val tester = StateRestorationTester(compose)
        var created = 0
        var outside: String? = null
        var inside: String? = null
        tester.setContent {
            outside = rememberSaveable { "outside-${++created}" }
            WithoutInstanceState {
                inside = rememberSaveable { "inside-${++created}" }
                Text(inside.orEmpty())
            }
        }
        assertEquals("outside-1", outside)
        assertEquals("inside-2", inside)

        tester.emulateSavedInstanceStateRestore()

        assertEquals("the tester restores state outside the root", "outside-1", outside)
        assertEquals("the root's value was not saved, so it is created again", "inside-3", inside)
    }
}
