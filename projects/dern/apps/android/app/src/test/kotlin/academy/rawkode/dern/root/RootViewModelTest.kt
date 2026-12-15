package academy.rawkode.dern.root

import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.ui.navigation.DernRoute
import android.os.Looper
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.CompletableDeferred
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/**
 * The root follows the device status, the lock epoch and the active
 * account, and owns the unlocked session: a lock ends it at once, a stale
 * answer never revives it, and an account switch replaces it.
 */
@RunWith(AndroidJUnit4::class)
@Config(application = TestRootApplication::class)
class RootViewModelTest {
    private val lock = FakeLockController()
    private val source = FakeRootSource()
    private val owner = object : ViewModelStoreOwner {
        override val viewModelStore = ViewModelStore()
    }

    private fun rootViewModel(): RootViewModel =
        ViewModelProvider.create(
            owner,
            viewModelFactory { initializer { RootViewModel(source, lock) } },
        )[RootViewModel::class]

    private fun idle() = shadowOf(Looper.getMainLooper()).idle()

    @After
    fun clearStore() = owner.viewModelStore.clear()

    @Test
    fun startsLoadingThenFollowsTheStatus() {
        source.status = DeviceStatus.NOT_SET_UP
        val gate = CompletableDeferred<Unit>()
        source.gate = gate
        val root = rootViewModel()
        assertEquals(Root.Loading, root.state.value.root)

        gate.complete(Unit)
        idle()
        assertEquals(Root.NotSetUp, root.state.value.root)

        source.status = DeviceStatus.LOCKED
        root.refresh()
        idle()
        assertEquals(Root.Locked, root.state.value.root)
        assertNull(root.session)
    }

    @Test
    fun anUnlockedStatusCreatesASessionForTheActiveAccount() {
        source.status = DeviceStatus.UNLOCKED
        val root = rootViewModel()
        idle()

        val unlocked = root.state.value.root as Root.Unlocked
        assertSame(root.session, unlocked.session)
        assertEquals("did:plc:first", unlocked.session.did)
        assertEquals(0L, unlocked.session.epoch)
        assertEquals(listOf<DernRoute>(DernRoute.Vaults), unlocked.session.backStack.toList())
    }

    @Test
    fun refreshingWhileUnlockedKeepsTheSession() {
        source.status = DeviceStatus.UNLOCKED
        val root = rootViewModel()
        idle()
        val session = root.session!!
        session.open(DernRoute.Settings)
        val probe = ProbeViewModel.of(session)

        root.refresh()
        idle()

        assertSame(session, root.session)
        assertEquals(listOf(DernRoute.Vaults, DernRoute.Settings), session.backStack.toList())
        assertFalse(probe.cleared)
    }

    @Test
    fun aLockEndsTheSessionAtOnceAndShowsTheLockScreen() {
        source.status = DeviceStatus.UNLOCKED
        val root = rootViewModel()
        idle()
        val session = root.session!!
        session.open(DernRoute.Settings)
        val probe = ProbeViewModel.of(session)

        // Rust locked: the status a refresh reads is locked too.
        source.status = DeviceStatus.LOCKED
        lock.bump()
        idle()

        assertTrue("the session's ViewModels are cleared", probe.cleared)
        assertTrue("the back stack is empty", session.backStack.isEmpty())
        assertFalse(session.isActive)
        assertNull(root.session)
        assertEquals(RootUiState(Root.Locked, 1L), root.state.value)
    }

    @Test
    fun aLockShowsTheLockScreenBeforeRustAnswers() {
        source.status = DeviceStatus.UNLOCKED
        val root = rootViewModel()
        idle()

        source.status = DeviceStatus.LOCKED
        source.gate = CompletableDeferred()
        lock.bump()
        idle()

        assertEquals("the lock screen shows while the status read waits", RootUiState(Root.Locked, 1L), root.state.value)
        source.gate?.complete(Unit)
        idle()
        assertEquals(RootUiState(Root.Locked, 1L), root.state.value)
    }

    @Test
    fun anAccountResetLeadsToOnboarding() {
        source.status = DeviceStatus.UNLOCKED
        val root = rootViewModel()
        idle()

        source.status = DeviceStatus.NOT_SET_UP
        lock.onAccountReset()
        idle()

        assertEquals(RootUiState(Root.NotSetUp, 1L), root.state.value)
        assertNull(root.session)
    }

    @Test
    fun anUnlockedAnswerThatArrivesAfterALockIsDropped() {
        source.status = DeviceStatus.LOCKED
        val root = rootViewModel()
        idle()

        // A refresh reads "unlocked", but a lock lands before it applies.
        source.status = DeviceStatus.UNLOCKED
        val gate = CompletableDeferred<Unit>()
        source.gate = gate
        root.refresh()
        idle()
        source.status = DeviceStatus.LOCKED
        lock.bump()
        gate.complete(Unit)
        idle()

        assertEquals(RootUiState(Root.Locked, 1L), root.state.value)
        assertNull(root.session)
    }

    @Test
    fun aFailedStatusReadShowsTheLockScreen() {
        source.failure = DernFailure.Failed("unavailable")
        val root = rootViewModel()
        idle()

        assertEquals(Root.Locked, root.state.value.root)
    }

    @Test
    fun unlockingAgainAfterALockStartsANewSession() {
        source.status = DeviceStatus.UNLOCKED
        val root = rootViewModel()
        idle()
        val first = root.session!!

        source.status = DeviceStatus.LOCKED
        lock.bump()
        idle()
        source.status = DeviceStatus.UNLOCKED
        root.refresh()
        idle()

        val second = root.session!!
        assertNotSame(first, second)
        assertEquals(1L, second.epoch)
        assertEquals(listOf<DernRoute>(DernRoute.Vaults), second.backStack.toList())
    }

    @Test
    fun anAccountSwitchClearsTheSessionAndStartsOneForTheNewAccount() {
        source.status = DeviceStatus.UNLOCKED
        val root = rootViewModel()
        idle()
        val first = root.session!!
        first.open(DernRoute.Settings)
        val probe = ProbeViewModel.of(first)

        root.switchAccount("did:plc:second")
        assertTrue("the old account's state is gone before the switch runs", probe.cleared)
        idle()

        assertEquals(listOf("did:plc:second"), source.switches)
        assertTrue(first.backStack.isEmpty())
        val second = root.session!!
        assertNotSame(first, second)
        assertEquals("did:plc:second", second.did)
        assertEquals(listOf<DernRoute>(DernRoute.Vaults), second.backStack.toList())
        assertSame(second, (root.state.value.root as Root.Unlocked).session)
    }

    @Test
    fun anExpiredSignInShowsTheBannerAndKeepsTheRoot() {
        source.status = DeviceStatus.UNLOCKED
        val root = rootViewModel()
        idle()
        val session = root.session!!

        root.onSessionExpired()

        assertTrue(session.sessionExpired)
        assertSame(session, (root.state.value.root as Root.Unlocked).session)
    }

    @Test
    fun aRepositoryReportOfAnExpiredSignInShowsTheBannerAndSigningInAgainKeepsTheRoot() {
        source.status = DeviceStatus.UNLOCKED
        val root = rootViewModel()
        idle()
        val session = root.session!!
        val probe = ProbeViewModel.of(session)
        val readsBefore = source.statusReads

        source.expiries.tryEmit(lock.lockEpoch.value)
        idle()
        assertTrue(session.sessionExpired)

        root.signInAgain()
        idle()

        assertEquals(1, source.reauthorizations)
        assertFalse("success hides the banner", session.sessionExpired)
        assertSame("the root never changed", session, (root.state.value.root as Root.Unlocked).session)
        assertTrue(session.isActive)
        assertFalse("the session's state was kept", probe.cleared)
        assertEquals("no status read, no new graph", readsBefore, source.statusReads)
    }

    @Test
    fun aFailedSignInKeepsTheBannerAndSaysWhy() {
        source.status = DeviceStatus.UNLOCKED
        val root = rootViewModel()
        idle()
        val session = root.session!!
        root.onSessionExpired()
        source.reauthorizeFailure = DernFailure.Failed("The sign-in was cancelled.")

        root.signInAgain()
        idle()

        assertTrue(session.sessionExpired)
        assertEquals("The sign-in was cancelled.", session.signInMessage)
        assertFalse(session.signingIn)
        assertSame(session, (root.state.value.root as Root.Unlocked).session)
    }

    @Test
    fun anExpiryFromBeforeTheLastLockShowsNothing() {
        source.status = DeviceStatus.UNLOCKED
        val root = rootViewModel()
        idle()
        val staleEpoch = lock.lockEpoch.value
        lock.lockNow(academy.rawkode.dern.core.LockReason.EXPLICIT)
        idle()
        root.refresh()
        idle()
        val session = root.session!!

        source.expiries.tryEmit(staleEpoch)
        idle()

        assertFalse(session.sessionExpired)
    }

    @Test
    fun clearingTheRootEndsTheSession() {
        source.status = DeviceStatus.UNLOCKED
        val root = rootViewModel()
        idle()
        val probe = ProbeViewModel.of(root.session!!)

        owner.viewModelStore.clear()

        assertTrue(probe.cleared)
    }

    @Test
    fun theSessionsRouteStoresAreClearedWithIt() {
        val session = SessionHolder(epoch = 0, did = "did:plc:first")
        val stores = session.entryStores()
        val routeOwner = stores.owner("route")
        val probe = ViewModelProvider.create(
            routeOwner,
            viewModelFactory { initializer { ProbeViewModel() } },
        )[ProbeViewModel::class]

        session.end()

        assertTrue(probe.cleared)
        assertEquals(0, stores.size)
    }

    @Test
    fun theFirstEntryOfTheBackStackIsNeverPopped() {
        val session = SessionHolder(epoch = 0, did = "did:plc:first")
        assertFalse(session.back())
        session.open(DernRoute.Settings)
        assertTrue(session.back())
        session.selectTab(DernRoute.Generator)
        assertEquals(listOf<DernRoute>(DernRoute.Generator), session.backStack.toList())

        session.end()
        session.open(DernRoute.Settings)
        assertTrue("an ended session takes no route", session.backStack.isEmpty())
    }
}
