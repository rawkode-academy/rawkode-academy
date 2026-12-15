package academy.rawkode.dern.root

import academy.rawkode.dern.core.PdsPurgeSummary
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.purge.PurgeService
import academy.rawkode.dern.purge.PurgeSummary
import academy.rawkode.dern.purge.PurgeSummaryHolder
import academy.rawkode.dern.purge.PurgeSummaryOverlay
import academy.rawkode.dern.purge.PurgeTags
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.ui.secure.SessionActivity
import android.Manifest
import android.app.Application
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/**
 * The PDS purge is wired into the root: the Danger Zone route draws the
 * signed-in purge page, and the summary shows above the onboarding graph
 * that follows the reset.
 */
@RunWith(AndroidJUnit4::class)
@Config(application = TestRootApplication::class)
class PurgeWiringTest {
    @get:Rule
    val compose = createComposeRule()

    private val holder = PurgeSummaryHolder()

    private val service = object : PurgeService {
        override val lockEpoch: StateFlow<Long> = MutableStateFlow(0L)
        override suspend fun reauthenticationMethod() = ReauthenticationMethod.Passphrase
        override suspend fun preview() = summary()
        override suspend fun previewWithSignIn(handle: String) = summary()
        override suspend fun purge(confirmDid: String, passphrase: SecretInput?) = summary()
        override suspend fun purgeWithSignIn(handle: String, confirmDid: String) = summary()
        override suspend fun cancelPendingSignIn() {}
        override suspend fun submitSignInCallback(callbackUrl: String) {}
    }

    private val dependencies = object : RootDependencies by FakeRootDependencies() {
        override val purge: PurgeService = service
    }

    private fun summary() = PdsPurgeSummary(
        did = "did:plc:me",
        publicRecordCount = 2u,
        ownedVaultSpaces = listOf("at:space/did:plc:me/vault"),
        pairingSpaces = emptyList(),
        sharedVaultSpaces = emptyList(),
        spaceRecordCount = 5u,
    )

    @Before
    fun grantOverlayHiding() {
        shadowOf(ApplicationProvider.getApplicationContext<Application>())
            .grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
    }

    @Test
    fun theDangerZoneRouteDrawsTheSignedInPurgeAndCloseLeavesIt() {
        val session = SessionHolder(0, "did:plc:me")
        session.open(DernRoute.PdsPurge)
        compose.setContent {
            DernRoot(
                state = RootUiState(Root.Unlocked(session), 0),
                lockEpoch = 0,
                windowShielded = false,
                captureAllowed = false,
                sessionActivity = SessionActivity.None,
                onLock = {},
                routeContent = { route, holderSession -> FeatureRouteScreen(route, holderSession, dependencies, holder) },
            )
        }
        compose.waitForIdle()

        compose.onNodeWithTag(PurgeTags.PLAN).assertExists()
        compose.onNodeWithText("did:plc:me").assertExists()
        compose.onNodeWithTag(PurgeTags.CLOSE).performClick()
        compose.waitForIdle()

        assertEquals(listOf<DernRoute>(DernRoute.Vaults), session.backStack.toList())
    }

    @Test
    fun theSummaryShowsAboveTheOnboardingGraphAfterTheReset() {
        compose.setContent {
            DernRoot(
                state = RootUiState(Root.NotSetUp, 1),
                lockEpoch = 1,
                windowShielded = false,
                captureAllowed = false,
                sessionActivity = SessionActivity.None,
                onLock = {},
                purgeSummary = { PurgeSummaryOverlay(holder.summary, 1, onDismiss = holder::dismiss) },
            )
        }
        compose.runOnUiThread { holder.publish(PurgeSummary.of(summary())) }
        compose.waitForIdle()

        compose.onNodeWithTag(RootTags.ONBOARDING).assertExists()
        compose.onNodeWithText("PDS purge complete").assertExists()
        compose.onNodeWithText("did:plc:me", substring = true).assertDoesNotExist()
    }
}
