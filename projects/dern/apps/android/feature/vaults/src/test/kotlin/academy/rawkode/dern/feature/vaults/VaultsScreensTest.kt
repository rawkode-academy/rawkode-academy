package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.VaultList
import academy.rawkode.dern.ui.navigation.ItemShelf
import academy.rawkode.dern.ui.text.CLOSE_SEARCH_LABEL
import academy.rawkode.dern.ui.text.DernSecretEditText
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import android.Manifest
import android.app.Application
import android.view.View
import android.view.ViewGroup
import android.view.inspector.WindowInspector
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.isPopup
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.flow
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
    private fun showHome(
        fakes: FakeVaults,
        navigator: VaultsNavigator = RecordingNavigator(),
        dependencies: VaultsDependencies = fakes.dependencies,
    ): () -> VaultsHomeViewModel {
        var model: VaultsHomeViewModel? = null
        compose.setContent {
            WithSnackbars {
                model = viewModel(factory = VaultsHomeViewModel.factory(dependencies))
                VaultsHomeRoute(dependencies, navigator)
            }
        }
        compose.waitForIdle()
        return { model!! }
    }

    /** Opens the menu behind the title, which lists the vaults. */
    private fun openVaults() {
        compose.onNodeWithText(VaultsHomeTexts.ALL_VAULTS).performClick()
    }

    /** Types into the search, which is a native field and has no Compose text action. */
    private fun typeInSearch(text: String) {
        fun fields(view: View): List<DernSecretEditText> = when (view) {
            is DernSecretEditText -> listOf(view)
            is ViewGroup -> (0 until view.childCount).flatMap { fields(view.getChildAt(it)) }
            else -> emptyList()
        }
        compose.runOnIdle { WindowInspector.getGlobalWindowViews().flatMap(::fields).single().append(text) }
        compose.waitForIdle()
    }

    @Composable
    private fun WithSnackbars(content: @Composable () -> Unit) {
        val snackbars = remember { SnackbarHostState() }
        CompositionLocalProvider(LocalSnackbarHostState provides snackbars) {
            // As the shell does: under the screen, never over its bottom bar.
            Column(Modifier.fillMaxSize()) {
                Box(Modifier.weight(1f)) { content() }
                SnackbarHost(snackbars)
            }
        }
    }

    @Test
    fun cachedVaultsRenderBeforeTheVerifiedListReturns() {
        val fakes = FakeVaults()
        val slow = CompletableDeferred<Unit>()
        fakes.source.verification = slow

        showHome(fakes)

        openVaults()
        compose.onNodeWithText("cached").assertExists()
        compose.onNodeWithText(VaultsHomeTexts.CHECKING).assertExists()
        assertTrue("vaults() is still running", fakes.source.count("vaults") == 1 && !slow.isCompleted)

        slow.complete(Unit)
        compose.waitForIdle()
        compose.onNodeWithText("verified").assertExists()
        compose.onNodeWithText("cached").assertDoesNotExist()
        compose.onNodeWithText(VaultsHomeTexts.CHECKING).assertDoesNotExist()
    }

    @Test
    fun theHomeOpensAtItsFavouritesHoweverLateTheyCome() {
        val index = List(40) { searchItem("Item ${it + 10}", favorite = it < 3) }
        val fakes = FakeVaults(FakeVaultsSource(index = index))
        val slow = CompletableDeferred<Unit>()
        val source = object : VaultsSource by fakes.source {
            override fun observeVaults() = flow {
                slow.await()
                emit(VaultList(fakes.source.verified, verified = true))
            }
        }
        showHome(fakes, dependencies = fakes.dependencies(source))
        slow.complete(Unit)
        compose.waitForIdle()

        // The first one is in the strip of favourites and in the list under it.
        compose.onAllNodesWithText("Item 10").assertCountEquals(2)
        compose.onAllNodesWithText("Item 10").onFirst().assertIsDisplayed()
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
        val model = showHome(fakes)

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
        assertEquals("the new vault is shown", vault("Work").reference, model().state.value.vault)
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
        // "Sync N" and Refresh live in the shell's app bar, on every tab.
        compose.onNodeWithText("Sync now").assertDoesNotExist()
    }

    private fun twoVaults() = FakeVaults(
        FakeVaultsSource(
            verified = listOf(vault("personal"), vault("work")),
            index = listOf(
                searchItem("GitHub", username = "sam@example.com"),
                searchItem("Office door", vault = vault("work").reference),
            ),
        ),
    )

    @Test
    fun theTitleChoosesTheVault() {
        val navigator = RecordingNavigator()
        showHome(twoVaults(), navigator)
        compose.onNodeWithText("GitHub").assertExists()

        openVaults()
        compose.onNode(hasText("work") and hasAnyAncestor(isPopup())).performClick()

        compose.onNodeWithText("Office door").assertExists()
        compose.onNodeWithText("GitHub").assertDoesNotExist()
        assertTrue("nothing is pushed", navigator.opened.isEmpty())
    }

    @Test
    fun aRowCopiesItsPasswordWithoutOpening() {
        val fakes = twoVaults()
        val navigator = RecordingNavigator()
        showHome(fakes, navigator)
        compose.onNodeWithText("sam@example.com").assertExists()

        compose.onNodeWithContentDescription("Copy password for GitHub").performClick()
        compose.waitForIdle()

        assertEquals(listOf("field:password"), fakes.clipboard.copies)
        assertTrue(navigator.opened.isEmpty())

        compose.onNodeWithText("GitHub").performClick()
        assertEquals(listOf("item:id-GitHub"), navigator.opened)
    }

    @Test
    fun theFilterLeadsToTypesTheArchiveAndTrash() {
        val navigator = RecordingNavigator()
        showHome(twoVaults(), navigator)

        for (shelf in ItemShelf.entries) {
            compose.onNodeWithContentDescription(VaultsHomeTexts.FILTER).performClick()
            compose.onNode(hasText(shelf.label) and hasAnyAncestor(isPopup())).performClick()
        }

        assertEquals(listOf("Archived:null", "Trash:null"), navigator.opened)
    }

    @Test
    fun theSearchOpensFromTheBottomAndOffersEveryCopyOfTheBestMatch() {
        val fakes = twoVaults()
        showHome(fakes)

        compose.onNodeWithText(VaultsHomeTexts.search(2)).performClick()
        typeInSearch("git")
        compose.onNodeWithContentDescription("Copy username for GitHub").performClick()
        compose.waitForIdle()

        assertEquals(listOf("public:sam@example.com"), fakes.clipboard.copies)

        compose.onNodeWithContentDescription(CLOSE_SEARCH_LABEL).performClick()
        compose.onNodeWithTag(VaultsHomeTexts.HOME_LIST_TAG).assertExists()
    }

    @Test
    @Config(qualifiers = "w1000dp-h800dp")
    fun aWideScreenShowsTheVaultsBesideTheirItems() {
        val navigator = RecordingNavigator()
        showHome(twoVaults(), navigator)

        compose.onNode(hasText("work") and hasAnyAncestor(hasTestTag(VaultsHomeTexts.VAULT_PANE_TAG))).performClick()
        compose.waitForIdle()

        assertTrue("nothing is pushed", navigator.opened.isEmpty())
        compose.onNodeWithText("Office door").assertExists()
        compose.onNodeWithText("GitHub").assertDoesNotExist()
    }

    @Test
    fun purgingATrashItemAsksFirst() {
        val fakes = FakeVaults()
        val reference = vault("verified").reference
        fakes.source.cached = listOf(vault("verified"))
        fakes.source.trashed[reference] = listOf(itemSummary("Gone", trashed = true))
        compose.setContent {
            VaultItemsRoute(reference, ItemShelf.Trash, fakes.dependencies, RecordingNavigator())
        }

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
        compose.onAllNodesWithText("Pinned").assertCountEquals(2)

        fakes.lock()
        compose.waitForIdle()

        compose.onNodeWithText("Pinned").assertDoesNotExist()
        compose.onNodeWithText("verified").assertDoesNotExist()
        assertEquals(0, model().indexedItemCount)
    }
}
