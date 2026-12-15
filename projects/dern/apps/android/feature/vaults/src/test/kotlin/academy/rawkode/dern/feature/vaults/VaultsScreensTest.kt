package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.data.DernFailure
import android.Manifest
import android.app.Application
import androidx.test.core.app.ApplicationProvider
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.isPopup
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.CompletableDeferred
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** The vaults screens as the user sees them, over a fake source. */
@RunWith(AndroidJUnit4::class)
class VaultsScreensTest {
    @get:Rule
    val compose = createComposeRule()

    @Before
    fun grantOverlayHiding() {
        // The Dern dialogs hide other apps' overlays; the merged manifest
        // declares the permission, and Robolectric grants nothing by itself.
        shadowOf(ApplicationProvider.getApplicationContext<Application>())
            .grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
    }

    /** The home, under a snackbar host like the shell's; returns its ViewModel. */
    private fun showHome(fakes: FakeVaults, navigator: VaultsNavigator = RecordingNavigator()): () -> VaultsHomeViewModel {
        var model: VaultsHomeViewModel? = null
        compose.setContent {
            WithSnackbars {
                model = viewModel(factory = VaultsHomeViewModel.factory(fakes.dependencies))
                VaultsHomeRoute(fakes.dependencies, navigator)
            }
        }
        compose.waitForIdle()
        return { model!! }
    }

    /** Scrolls the home list until [text] is composed: the vaults sit below the favourites and the contact card. */
    private fun scrollHomeTo(text: String) {
        compose.onNodeWithTag(VaultsHomeTexts.HOME_LIST_TAG).performScrollToNode(hasText(text))
    }

    @Composable
    private fun WithSnackbars(content: @Composable () -> Unit) {
        val snackbars = remember { SnackbarHostState() }
        CompositionLocalProvider(LocalSnackbarHostState provides snackbars) {
            Box(Modifier.fillMaxSize()) {
                content()
                SnackbarHost(snackbars, Modifier.align(Alignment.BottomCenter))
            }
        }
    }

    @Test
    fun cachedVaultsRenderBeforeTheVerifiedListReturns() {
        val fakes = FakeVaults()
        val slow = CompletableDeferred<Unit>()
        fakes.source.verification = slow

        showHome(fakes)

        scrollHomeTo("cached")
        compose.onNodeWithText("cached").assertExists()
        compose.onNodeWithText(VaultsHomeTexts.CHECKING).assertExists()
        assertTrue("vaults() is still running", fakes.source.count("vaults") == 1 && !slow.isCompleted)

        slow.complete(Unit)
        compose.waitForIdle()
        scrollHomeTo("verified")
        compose.onNodeWithText("verified").assertExists()
        compose.onNodeWithText("cached").assertDoesNotExist()
        compose.onNodeWithText(VaultsHomeTexts.CHECKING).assertDoesNotExist()
    }

    @Test
    fun searchShowsHitsFromTheIndexInMemory() {
        val fakes = FakeVaults(FakeVaultsSource(index = listOf(searchItem("GitHub"), searchItem("Bank"))))
        val model = showHome(fakes)
        val calls = fakes.source.calls.size

        compose.runOnIdle { model().onQueryChange("git") }

        compose.onNodeWithTag(VaultsHomeTexts.SEARCH_RESULTS_TAG).assertExists()
        compose.onNode(hasText("GitHub") and hasAnyAncestor(hasTestTag(VaultsHomeTexts.SEARCH_RESULTS_TAG)))
            .assertExists()
        compose.onNodeWithText("Bank").assertDoesNotExist()
        assertEquals(calls, fakes.source.calls.size)
    }

    @Test
    fun theOwnersFingerprintIsShownBeforeJoining() {
        val fakes = FakeVaults()
        val model = showHome(fakes)

        compose.runOnIdle {
            model().openJoinVault()
            model().checkOwner("at:space/did:plc:owner/academy.rawkode.dern.vault/shared")
        }

        compose.onNodeWithTag(VaultDialogTexts.FINGERPRINT_TAG).assertTextEquals("ab12 cd34 ef56")
        compose.onNodeWithTag(VaultDialogTexts.OWNER_TAG).assertTextEquals("did:plc:owner")
        assertEquals(0, fakes.source.count("joinVault"))

        compose.onNodeWithText(VaultDialogTexts.CONFIRM_JOIN).performClick()
        compose.waitForIdle()

        assertEquals(
            listOf("at:space/did:plc:owner/academy.rawkode.dern.vault/shared" to "ab12 cd34 ef56"),
            fakes.source.joined,
        )
        compose.onNodeWithTag(VaultDialogTexts.FINGERPRINT_TAG).assertDoesNotExist()
    }

    @Test
    fun joinErrorsShowAsSnackbars() {
        val fakes = FakeVaults()
        fakes.source.checkFailure = DernFailure.Failed("That is not a vault reference.")
        val model = showHome(fakes)

        compose.runOnIdle {
            model().openJoinVault()
            model().checkOwner("nonsense")
        }

        compose.onNodeWithText("That is not a vault reference.").assertExists()
        compose.onNode(hasText(VaultDialogTexts.JOIN_TITLE) and hasAnyAncestor(isDialog())).assertDoesNotExist()
    }

    @Test
    fun aFailedJoinShowsAsASnackbar() {
        val fakes = FakeVaults()
        fakes.source.joinFailure = DernFailure.Failed("The owner's key changed.")
        val model = showHome(fakes)

        compose.runOnIdle {
            model().openJoinVault()
            model().checkOwner("at:space/x")
        }
        compose.onNodeWithText(VaultDialogTexts.CONFIRM_JOIN).performClick()

        compose.onNodeWithText("The owner's key changed.").assertExists()
    }

    @Test
    fun anExpiredSignInAsksTheShellToOfferSigningIn() {
        val fakes = FakeVaults()
        val navigator = RecordingNavigator()
        fakes.source.checkFailure = DernFailure.SessionExpired("Your sign-in expired.")
        val model = showHome(fakes, navigator)

        compose.runOnIdle {
            model().openJoinVault()
            model().checkOwner("at:space/x")
        }
        compose.waitForIdle()

        assertTrue("session-expired" in navigator.opened)
    }

    @Test
    fun creatingAVaultFromTheMenu() {
        val fakes = FakeVaults()
        val navigator = RecordingNavigator()
        val model = showHome(fakes, navigator)

        compose.onNodeWithContentDescription(VaultsHomeTexts.VAULT_ACTIONS).performClick()
        compose.onNode(hasText(VaultsHomeTexts.CREATE_VAULT) and hasAnyAncestor(isPopup())).assertExists()
        compose.onNode(hasText(VaultsHomeTexts.CREATE_VAULT) and hasAnyAncestor(isPopup())).performClick()
        compose.onNodeWithText(VaultDialogTexts.PERSONAL_LABEL).assertExists()
        compose.onNodeWithText(VaultDialogTexts.NAME_LABEL).assertExists()
        compose.onNode(hasSetTextAction() and hasAnyAncestor(isDialog())).performTextInput("Work")
        compose.onNodeWithText(VaultDialogTexts.CREATE_CONFIRM).performClick()
        compose.waitForIdle()
        compose.onNodeWithText(VaultDialogTexts.PERSONAL_LABEL).assertDoesNotExist()
        assertEquals(1, fakes.source.count("createVault"))
        assertTrue("a phone opens the new vault's items", navigator.opened.any { it.startsWith("items:") && it.endsWith("/Work") })
    }

    @Test
    fun theMenuLeadsToImport() {
        val navigator = RecordingNavigator()
        showHome(FakeVaults(), navigator)

        compose.onNodeWithContentDescription(VaultsHomeTexts.VAULT_ACTIONS).performClick()
        compose.onNode(hasText(VaultsHomeTexts.IMPORT) and hasAnyAncestor(isPopup())).performClick()

        assertEquals(listOf("import"), navigator.opened)
    }

    @Test
    fun thePendingWritesBadgeShowsTheOutbox() {
        val fakes = FakeVaults()
        fakes.source.pending = List(2) {
            academy.rawkode.dern.core.PendingWriteSummary("w$it", "v", "V", "i", "I", "upsert", null, 0u, null)
        }
        showHome(fakes)

        compose.onNodeWithText(VaultsHomeTexts.pending(2)).assertExists()
        compose.onNodeWithText(VaultsHomeTexts.SYNC_NOW).performClick()
        compose.waitForIdle()

        assertEquals(1, fakes.source.count("flushOutbox"))
        compose.onNodeWithText(VaultsHomeTexts.pending(2)).assertDoesNotExist()
        compose.onNodeWithText("Synced 2 changes").assertExists()
    }

    @Test
    fun aVaultOpensItsItemsOnAPhone() {
        val fakes = FakeVaults()
        val navigator = RecordingNavigator()
        showHome(fakes, navigator)

        scrollHomeTo("verified")
        compose.onNodeWithText("verified").performClick()

        assertEquals(listOf("items:${vault("verified").reference}"), navigator.opened)
    }

    @Test
    @Config(qualifiers = "w1000dp-h800dp")
    fun aWideScreenShowsTheItemsBesideTheHome() {
        val fakes = FakeVaults()
        fakes.source.cached = listOf(vault("verified"))
        fakes.source.items[vault("verified").reference] = listOf(itemSummary("Shown beside"))
        val navigator = RecordingNavigator()
        showHome(fakes, navigator)

        compose.onNodeWithText(VaultsHomeTexts.SELECT_LIST).assertExists()
        compose.onNodeWithText("verified").performClick()
        compose.waitForIdle()

        assertTrue("nothing is pushed", navigator.opened.isEmpty())
        compose.onNodeWithText("Shown beside").assertExists()
    }

    @Test
    fun purgingATrashItemAsksFirst() {
        val fakes = FakeVaults()
        val reference = vault("verified").reference
        fakes.source.cached = listOf(vault("verified"))
        fakes.source.trashed[reference] = listOf(itemSummary("Gone", trashed = true))
        var model: VaultItemsViewModel? = null
        compose.setContent {
            model = viewModel(factory = VaultItemsViewModel.factory(fakes.dependencies, reference))
            VaultItemsRoute(reference, fakes.dependencies, RecordingNavigator())
        }
        compose.runOnIdle { model!!.setFilter(ItemFilter.Trash) }

        compose.onNodeWithText(VaultItemsTexts.DELETE_PERMANENTLY).performClick()

        compose.onNodeWithText(VaultItemsTexts.PURGE_TITLE).assertExists()
        assertEquals(0, fakes.source.count("purgeTrashedItem"))

        compose.onNode(hasText(VaultItemsTexts.DELETE_PERMANENTLY) and hasAnyAncestor(isDialog())).performClick()
        compose.waitForIdle()

        assertEquals(listOf("id-Gone"), fakes.source.purged)
        compose.onNodeWithText("Gone").assertDoesNotExist()
    }

    @Test
    fun aLockEmptiesTheScreen() {
        val fakes = FakeVaults(FakeVaultsSource(index = listOf(searchItem("Pinned", favorite = true))))
        val model = showHome(fakes)
        compose.onNodeWithText("Pinned").assertExists()

        fakes.lock()
        compose.waitForIdle()

        compose.onNodeWithText("Pinned").assertDoesNotExist()
        compose.onNodeWithText("verified").assertDoesNotExist()
        assertEquals(0, model().indexedItemCount)
    }
}
