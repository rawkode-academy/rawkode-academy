package academy.rawkode.dern.root

import org.junit.Assert.assertTrue
import org.junit.Assert.assertNull
import academy.rawkode.dern.feature.passkeys.PasskeyTransfers
import academy.rawkode.dern.feature.passkeys.PasskeyTransferState
import academy.rawkode.dern.core.ReceivedPasskey
import academy.rawkode.dern.core.PasskeyChoiceResult
import academy.rawkode.dern.core.PasskeyChoice
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.recovery.PASTED_SHARES_LABEL
import academy.rawkode.dern.recovery.RecoveredSecret
import academy.rawkode.dern.recovery.RecoveryShares
import academy.rawkode.dern.recovery.SplitShares
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.ui.qr.QrMatrix
import academy.rawkode.dern.ui.secure.PRIVACY_SHIELD_LABEL
import academy.rawkode.dern.ui.secure.SessionActivity
import androidx.compose.material3.Text
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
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

    private fun show(
        state: RootUiState,
        lockEpoch: Long,
        windowShielded: Boolean = false,
        dependencies: RootDependencies? = null,
    ) {
        compose.setContent {
            DernRoot(
                state = state,
                lockEpoch = lockEpoch,
                windowShielded = windowShielded,
                captureAllowed = false,
                sessionActivity = SessionActivity.None,
                onLock = {},
                routeContent = { route, holder ->
                    if (dependencies == null) {
                        PlaceholderRouteScreen(route)
                    } else {
                        FeatureRouteScreen(route, holder, dependencies)
                    }
                },
            )
        }
    }

    /** Recovery shares that are never called: the test only navigates. */
    private object UnusedRecoveryShares : RecoveryShares {
        override suspend fun split(secret: SecretInput, threshold: Int, total: Int): SplitShares = error("not called")
        override suspend fun recover(pasted: SecretInput): RecoveredSecret = error("not called")
        override suspend fun qrMatrix(share: String): QrMatrix = error("not called")
    }

    private object UnusedClipboard : SensitiveClipboard {
        override val expiry: StateFlow<Long?> = MutableStateFlow(null)
        override suspend fun copyField(vault: String, item: String, field: String) = error("not called")
        override suspend fun copySecret(kind: SecretCopyKind, value: String) = error("not called")
        override suspend fun copyPublic(value: String) = error("not called")
        override suspend fun clearNow() = error("not called")
        override suspend fun refresh() = error("not called")
    }

    @Test
    fun theRecoverySharesRouteOpensTheShamirScreenOnTopOfSettings() {
        val session = SessionHolder(0, "did:plc:first").also { it.selectTab(DernRoute.Settings) }
        val dependencies = object : RootDependencies by FakeRootDependencies() {
            override val sensitiveClipboard = UnusedClipboard
            override val recoveryShares = UnusedRecoveryShares
        }
        show(RootUiState(Root.Unlocked(session), 0), lockEpoch = 0, dependencies = dependencies)

        // The settings hub's Recovery shares entry pushes this route.
        compose.runOnIdle { session.open(DernRoute.RecoveryShares) }
        compose.waitForIdle()

        assertEquals(listOf(DernRoute.Settings, DernRoute.RecoveryShares), session.backStack.toList())
        compose.onNodeWithText(PASTED_SHARES_LABEL).assertExists()
    }

    @Test
    fun withoutItsServicesTheRecoverySharesRouteShowsItsPlaceholder() {
        val session = SessionHolder(0, "did:plc:first").also { it.selectTab(DernRoute.Settings) }
        show(RootUiState(Root.Unlocked(session), 0), lockEpoch = 0, dependencies = FakeRootDependencies())

        compose.runOnIdle { session.open(DernRoute.RecoveryShares) }
        compose.waitForIdle()

        compose.onNodeWithText("Split a secret into shares and recover it here.").assertExists()
        compose.onNodeWithText(PASTED_SHARES_LABEL).assertDoesNotExist()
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
        show(RootUiState(Root.Unlocked(session), 0), lockEpoch = 0, dependencies = FakeRootDependencies())

        // The settings hub's Passkeys entry pushes this route.
        compose.runOnIdle { session.open(DernRoute.Passkeys) }
        compose.waitForIdle()

        assertEquals(listOf(DernRoute.Settings, DernRoute.Passkeys), session.backStack.toList())
        // The test application supplies no passkeys service, so the route shows its placeholder.
        compose.onNodeWithText("Your passkeys appear here.").assertExists()
    }

    /** A transfer whose state the test sets. */
    private class StatedTransfers(state: PasskeyTransferState) : PasskeyTransfers {
        override val state = MutableStateFlow(state)
        override fun start() = error("not called")
        override fun acknowledge() {
            state.value = PasskeyTransferState.Idle
        }
        override suspend fun refresh(): Boolean = state.value is PasskeyTransferState.Waiting
        override suspend fun received(): List<ReceivedPasskey> = error("not called")
        override suspend fun save(choices: List<PasskeyChoice>): List<PasskeyChoiceResult> = error("not called")
        override suspend fun forget() = error("not called")
    }

    private fun showWithTransfers(session: SessionHolder, transfers: PasskeyTransfers) = compose.setContent {
        DernRoot(
            state = RootUiState(Root.Unlocked(session), 0),
            lockEpoch = 0,
            windowShielded = false,
            captureAllowed = false,
            sessionActivity = SessionActivity.None,
            onLock = {},
            passkeyTransfers = transfers,
        )
    }

    @Test
    fun passkeysThatArrivedUnderALockAreOfferedOnceAfterUnlocking() {
        val session = SessionHolder(1, "did:plc:first")
        val transfers = StatedTransfers(PasskeyTransferState.Waiting(37))
        showWithTransfers(session, transfers)
        compose.waitForIdle()
        assertEquals(listOf(DernRoute.Vaults, DernRoute.ReceivedPasskeys), session.backStack.toList())

        // Leaving the screen keeps them, and doesn't bring the user straight back.
        compose.runOnIdle { session.back() }
        transfers.state.value = PasskeyTransferState.Waiting(36)
        compose.waitForIdle()
        assertEquals(listOf<DernRoute>(DernRoute.Vaults), session.backStack.toList())

        // The next transfer, for another vault, is offered again.
        transfers.state.value = PasskeyTransferState.Receiving
        compose.waitForIdle()
        transfers.state.value = PasskeyTransferState.Waiting(2)
        compose.waitForIdle()
        assertEquals(DernRoute.ReceivedPasskeys, session.backStack.last())
    }

    @Test
    fun aTransferThatEndedUnderALockIsSaidOnceAfterUnlocking() {
        val session = SessionHolder(1, "did:plc:first")
        val transfers = StatedTransfers(PasskeyTransferState.Ended("They waited too long."))
        showWithTransfers(session, transfers)
        compose.waitForIdle()

        compose.onNodeWithText("They waited too long.").assertExists()
        assertEquals(PasskeyTransferState.Idle, transfers.state.value)
        assertEquals(listOf<DernRoute>(DernRoute.Vaults), session.backStack.toList())
    }

    @Test
    fun theLockScreenSaysOnlyHowManyPasskeysWait() {
        assertNull(lockNotice(null))
        assertNull(lockNotice(PasskeyTransferState.Receiving))
        assertTrue(lockNotice(PasskeyTransferState.Waiting(37))!!.startsWith("37 passkeys arrived."))
        assertTrue(lockNotice(PasskeyTransferState.Waiting(1))!!.startsWith("1 passkey arrived."))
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
