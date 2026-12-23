package academy.rawkode.dern.root

import academy.rawkode.dern.core.AccountCheck
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemSummary
import academy.rawkode.dern.core.PendingWriteSummary
import academy.rawkode.dern.core.RichItemInput
import academy.rawkode.dern.core.SearchItemSummary
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.core.VaultItemSummary
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.data.ContactPicker
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.EditedItem
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.data.VaultList
import academy.rawkode.dern.feature.vaults.ContactCardLink
import academy.rawkode.dern.feature.vaults.ContactCardLinkStore
import academy.rawkode.dern.feature.vaults.VaultsDependencies
import academy.rawkode.dern.feature.vaults.VaultsHomeTexts
import academy.rawkode.dern.feature.vaults.VaultsHomeViewModel
import academy.rawkode.dern.feature.vaults.VaultsSource
import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.ui.navigation.ItemShelf
import academy.rawkode.dern.ui.secure.SessionActivity
import androidx.compose.material3.Text
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelStoreOwner
import androidx.lifecycle.viewmodel.compose.LocalViewModelStoreOwner
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.flowOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config

/** The unlocked shell draws the vaults feature, which navigates on the session and dies with it. */
@RunWith(AndroidJUnit4::class)
@Config(application = TestRootApplication::class)
class FeatureRoutesTest {
    @get:Rule
    val compose = createComposeRule()

    private val personal = VaultSummary("at:space/did:plc:me/academy.rawkode.dern.vault/personal", "Personal", "did:plc:me", 1u, emptyList(), "owner")
    private val lockEpoch = MutableStateFlow(0L)

    private val source = object : VaultsSource {
        override fun observeVaults() = flowOf(VaultList(listOf(personal), verified = true))
        override suspend fun cachedVaults() = listOf(personal)
        override suspend fun vaults() = listOf(personal)
        override suspend fun searchIndex() = listOf(
            SearchItemSummary(personal.reference, "id", "Pinned login", "#Login", emptyList(), emptyList(), true, false, false, false, 0u),
        )
        override suspend fun totpCode(vault: String, itemId: String): String = throw DernFailure.Failed("no")
        override suspend fun archivedItems(vault: String) = emptyList<ItemSummary>()
        override suspend fun trashedItems(vault: String) = emptyList<ItemSummary>()
        override suspend fun allArchivedItems() = emptyList<VaultItemSummary>()
        override suspend fun allTrashedItems() = emptyList<VaultItemSummary>()
        override suspend fun restoreTrashedItem(vault: String, itemId: String) = Unit
        override suspend fun purgeTrashedItem(vault: String, itemId: String) = Unit
        override suspend fun pendingWrites() = emptyList<PendingWriteSummary>()
        override suspend fun createVault(name: String, personal: Boolean): VaultSummary = throw DernFailure.Failed("no")
        override suspend fun checkVaultOwner(reference: String): AccountCheck = throw DernFailure.Failed("no")
        override suspend fun joinVault(reference: String, fingerprint: String): VaultSummary = throw DernFailure.Failed("no")
        override suspend fun item(vault: String, itemId: String): ItemDetail = throw DernFailure.Failed("no")
        override suspend fun saveItem(vault: String, edited: EditedItem?, input: RichItemInput): ItemDetail =
            throw DernFailure.Failed("no")
    }

    private val dependencies = object : RootDependencies by FakeRootDependencies() {
        override val vaults = VaultsDependencies(
            source = source,
            lockEpoch = lockEpoch,
            contactPicker = ContactPicker { null },
            contactCardLinks = object : ContactCardLinkStore {
                override fun load(): ContactCardLink? = null
                override fun save(link: ContactCardLink) = Unit
            },
            clipboard = object : SensitiveClipboard {
                override val expiry = MutableStateFlow<Long?>(null)
                override suspend fun copyField(vault: String, item: String, field: String) = error("not called")
                override suspend fun copySecret(kind: SecretCopyKind, value: String) = error("not called")
                override suspend fun copyPublic(value: String) = error("not called")
                override suspend fun clearNow() = error("not called")
                override suspend fun refresh() = error("not called")
            },
        )
    }

    private fun show(session: SessionHolder) {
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
    }

    @Test
    fun theVaultsTabShowsTheVaultsHome() {
        show(SessionHolder(0, "did:plc:me"))

        // Once among the favourites, once in the list.
        compose.onAllNodesWithText("Pinned login").assertCountEquals(2)
        compose.onNodeWithContentDescription(VaultsHomeTexts.VAULT_ACTIONS).assertExists()
    }

    @Test
    fun theArchiveOpensOnTheSessionBackStack() {
        val session = SessionHolder(0, "did:plc:me")
        show(session)

        compose.onNodeWithContentDescription(VaultsHomeTexts.FILTER).performClick()
        compose.onNodeWithText(ItemShelf.Archived.label).performClick()
        compose.waitForIdle()

        assertEquals(listOf(DernRoute.Vaults, DernRoute.VaultItems(null, ItemShelf.Archived)), session.backStack.toList())
        compose.onNodeWithContentDescription(BACK_ACTION_LABEL).performClick()
        compose.waitForIdle()
        assertEquals(listOf<DernRoute>(DernRoute.Vaults), session.backStack.toList())
    }

    @Test
    fun endingTheSessionClearsTheVaultsSearchIndex() {
        val session = SessionHolder(0, "did:plc:me")
        var home: VaultsHomeViewModel? = null
        compose.setContent {
            androidx.compose.runtime.CompositionLocalProvider(LocalViewModelStoreOwner provides (session as ViewModelStoreOwner)) {
                home = viewModel(factory = VaultsHomeViewModel.factory(dependencies.vaults))
            }
        }
        compose.waitForIdle()
        assertNotNull(home)
        assertEquals(1, home!!.indexedItemCount)

        compose.runOnIdle { session.end() }

        assertEquals(0, home!!.indexedItemCount)
        assertTrue(home!!.state.value.vaults.isEmpty())
    }

    @Test
    fun theNavigatorPushesRouteKeysOnly() {
        val session = SessionHolder(0, "did:plc:me")
        val navigator = SessionVaultsNavigator(session)

        navigator.openShelf(null, ItemShelf.Trash)
        navigator.openItem(personal.reference, "id")
        navigator.newItem(personal.reference)
        navigator.openImport()
        navigator.onSessionExpired()

        assertEquals(
            listOf(
                DernRoute.Vaults,
                DernRoute.VaultItems(null, ItemShelf.Trash),
                DernRoute.Item(personal.reference, "id"),
                DernRoute.NewItem(personal.reference),
                DernRoute.Import,
            ),
            session.backStack.toList(),
        )
        assertTrue(session.sessionExpired)

        session.end()
        navigator.openImport()
        assertTrue(session.backStack.isEmpty())
    }

    /** Counts the reads [ItemDetailRoute][academy.rawkode.dern.feature.vaults.ItemDetailRoute] makes: one per `LaunchedEffect(viewModel)`. */
    class ReadProbe : ViewModel() {
        var reads = 0
    }

    @Test
    fun anItemReadsAgainWhenTheUserComesBackFromTheEditor() {
        val session = SessionHolder(0, "did:plc:me")
        val item = DernRoute.Item(personal.reference, "id")
        val probes = mutableListOf<ReadProbe>()
        compose.setContent {
            DernRoot(
                state = RootUiState(Root.Unlocked(session), 0),
                lockEpoch = 0,
                windowShielded = false,
                captureAllowed = false,
                sessionActivity = SessionActivity.None,
                onLock = {},
                routeContent = { route, _ ->
                    if (route == item) {
                        // What ItemDetailRoute does: its ViewModel lives in
                        // the entry's store, its read in a LaunchedEffect.
                        val probe: ReadProbe = viewModel { ReadProbe() }
                        LaunchedEffect(probe) {
                            probe.reads += 1
                            probes += probe
                        }
                    }
                    Text(route.toString())
                },
            )
        }
        compose.runOnIdle { session.open(item) }
        compose.waitForIdle()
        compose.runOnIdle { session.open(DernRoute.EditItem(personal.reference, "id")) }
        compose.waitForIdle()
        compose.runOnIdle { session.back() }
        compose.waitForIdle()

        // NavDisplay draws only the top entry: coming back composes the
        // item again, with the same ViewModel, and its read runs again.
        assertEquals(2, probes.size)
        assertTrue(probes[0] === probes[1])
        assertEquals(2, probes[0].reads)
    }

    @Test
    fun theItemNavigatorEditsByRouteKeyAndLeavesOnlyItsOwnEntry() {
        val session = SessionHolder(0, "did:plc:me")
        val item = DernRoute.Item(personal.reference, "id")
        session.open(DernRoute.VaultItems(personal.reference, ItemShelf.Archived))
        session.open(item)
        val navigator = SessionItemDetailNavigator(session, item)

        navigator.editItem(personal.reference, "id")
        assertEquals(DernRoute.EditItem(personal.reference, "id"), session.backStack.last())
        // The editor is on top: leaving the item must not pop it.
        navigator.close()
        assertEquals(DernRoute.EditItem(personal.reference, "id"), session.backStack.last())

        session.back()
        navigator.close()
        assertEquals(listOf(DernRoute.Vaults, DernRoute.VaultItems(personal.reference, ItemShelf.Archived)), session.backStack.toList())

        navigator.onSessionExpired()
        assertTrue(session.sessionExpired)
    }
}
