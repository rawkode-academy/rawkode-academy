package academy.rawkode.dern.root

import academy.rawkode.dern.core.FieldSpec
import academy.rawkode.dern.core.FieldTier
import academy.rawkode.dern.core.GeneratedSecretInfo
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemTypeInfo
import academy.rawkode.dern.core.PendingWriteSummary
import academy.rawkode.dern.core.RichItemInput
import academy.rawkode.dern.core.SshKeyAlgorithm
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.DocumentIo
import academy.rawkode.dern.data.EditedItem
import academy.rawkode.dern.feature.vaults.FieldGeneration
import academy.rawkode.dern.feature.vaults.FieldGenerator
import academy.rawkode.dern.feature.vaults.ItemEditorDependencies
import academy.rawkode.dern.feature.vaults.ItemEditorSource
import academy.rawkode.dern.feature.vaults.ItemEditorTexts
import academy.rawkode.dern.feature.vaults.ItemEditorViewModel
import academy.rawkode.dern.feature.vaults.ItemSecretGenerator
import academy.rawkode.dern.feature.vaults.SshKeyDefaults
import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.ui.secure.SessionActivity
import android.Manifest
import android.app.Application
import android.net.Uri
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/**
 * The item editor inside the unlocked session: it opens on New item and
 * Edit item, a save leaves with the "Sync pending" notice, and the shell's
 * Back and tabs ask before they drop unsaved changes.
 */
@RunWith(AndroidJUnit4::class)
@Config(application = TestRootApplication::class)
class ItemEditorRouteTest {
    @get:Rule
    val compose = createComposeRule()

    private val vault = "at:space/did:plc:me/academy.rawkode.dern.vault/personal"

    private class OneTypeSource : ItemEditorSource {
        val saves = mutableListOf<RichItemInput>()

        override suspend fun writableVaults(): List<VaultSummary> = emptyList()

        override suspend fun itemTypes(vault: String) = listOf(
            ItemTypeInfo(
                "#Login",
                "A sign-in",
                listOf(
                    FieldSpec("username", false, false, false, null, FieldTier.PRIMARY),
                    FieldSpec("password", false, true, false, null, FieldTier.PRIMARY),
                ),
                false,
            ),
        )

        override suspend fun item(vault: String, itemId: String): ItemDetail = throw DernFailure.Failed("none")

        override suspend fun secretKeys(vault: String, kind: String, keys: Collection<String>) =
            keys.filterTo(LinkedHashSet()) { it != "username" }

        override suspend fun save(vault: String, edited: EditedItem?, input: RichItemInput): PendingWriteSummary {
            saves += input
            return PendingWriteSummary("write", vault, "Personal", "item", input.name, "upsert", null, 0uL, null)
        }

        override suspend fun publish(write: PendingWriteSummary) = error("no files here")

        override suspend fun attach(write: PendingWriteSummary, filename: String, mimeType: String, data: ByteArray) =
            error("no files here")
    }

    private object NoDocuments : DocumentIo {
        override suspend fun pickForCreate(name: String, mimeType: String, localOnly: Boolean) = error("unused")

        override suspend fun write(uri: Uri, bytes: ByteArray) = error("unused")

        override suspend fun delete(uri: Uri) = error("unused")

        override suspend fun pickForOpen(mimeTypes: List<String>) = error("unused")
    }

    private object NoGenerator : ItemSecretGenerator {
        override fun sshDefaults() = SshKeyDefaults(SshKeyAlgorithm.ED25519, "")

        override fun describe(generator: FieldGenerator) = ""

        override suspend fun generate(generation: FieldGeneration, domain: String?, record: Boolean) =
            throw DernFailure.Failed("no generator")

        override suspend fun generateSshKey(algorithm: SshKeyAlgorithm, comment: String): GeneratedSecretInfo = error("unused")
    }

    private val source = OneTypeSource()
    private val dependencies = FakeRootDependencies().apply {
        itemEditor = ItemEditorDependencies(source, NoGenerator, NoDocuments, MutableStateFlow(0L))
    }

    private fun show(session: SessionHolder) {
        // The Dern dialogs hide other apps' overlays; Robolectric grants nothing.
        shadowOf(ApplicationProvider.getApplicationContext<Application>())
            .grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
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
        compose.waitForIdle()
    }

    private fun newItemSession() = SessionHolder(0, "did:plc:me").apply { open(DernRoute.NewItem(vault)) }

    @Test
    fun aSaveLeavesTheEditorWithTheSyncPendingNotice() {
        val session = newItemSession()
        show(session)

        compose.onNodeWithText(ItemEditorTexts.NAME).performTextInput("Mail")
        compose.onNodeWithText(ItemEditorTexts.SAVE).performClick()
        compose.waitForIdle()

        assertEquals("Mail", source.saves.single().name)
        assertEquals(listOf<DernRoute>(DernRoute.Vaults), session.backStack.toList())
        compose.onNodeWithText(ItemEditorViewModel.savedNotice("Mail")).assertExists()
    }

    @Test
    fun theAppBarBackAsksBeforeItDropsChanges() {
        val session = newItemSession()
        show(session)
        compose.onNodeWithText(ItemEditorTexts.NAME).performTextInput("Mail")

        compose.onNodeWithContentDescription(BACK_ACTION_LABEL).performClick()
        compose.waitForIdle()
        assertEquals(2, session.backStack.size)
        compose.onNodeWithText(ItemEditorTexts.DISCARD_TITLE).assertExists()

        compose.onNodeWithText(ItemEditorTexts.DISCARD).performClick()
        compose.waitForIdle()
        assertEquals(listOf<DernRoute>(DernRoute.Vaults), session.backStack.toList())
        assertEquals(emptyList<RichItemInput>(), source.saves)
    }

    @Test
    @Config(qualifiers = "w800dp-h900dp")
    fun aTabAsksBeforeItDropsChangesAndKeepEditingStays() {
        val session = newItemSession()
        show(session)
        compose.onNodeWithText(ItemEditorTexts.NAME).performTextInput("Mail")

        compose.onNodeWithText("Generator").performClick()
        compose.waitForIdle()
        compose.onNodeWithText(ItemEditorTexts.KEEP_EDITING).performClick()
        compose.waitForIdle()

        assertEquals(DernRoute.NewItem(vault), session.backStack.last())
    }

    @Test
    fun withoutChangesTheBackArrowLeavesAtOnce() {
        val session = newItemSession()
        show(session)

        compose.onNodeWithContentDescription(BACK_ACTION_LABEL).performClick()
        compose.waitForIdle()

        assertEquals(listOf<DernRoute>(DernRoute.Vaults), session.backStack.toList())
    }
}
