package academy.rawkode.dern.feature.passkeys

import academy.rawkode.dern.ui.reauthentication.RISK_ACKNOWLEDGEMENT_LABEL
import academy.rawkode.dern.ui.text.DernSecretEditText
import academy.rawkode.dern.ui.theme.DernTheme
import android.Manifest
import android.app.Application
import android.os.Looper
import android.text.InputType
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import android.widget.TextView
import androidx.activity.ComponentActivity
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf

/**
 * The Passkeys screen as a user drives it, over the real service and
 * repository: the export cannot go on until the risk box is ticked, the
 * exported CXF never reaches the semantics tree or any view, and a deletion
 * asks for a confirmation and then a re-authentication.
 */
@RunWith(AndroidJUnit4::class)
class PasskeysScreenTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val harness = PasskeysHarness()
    private val client = harness.client
    private val owner = object : ViewModelStoreOwner {
        override val viewModelStore = ViewModelStore()
    }
    private lateinit var model: PasskeysViewModel
    private val transfers = FakeTransfers()
    private var opened = 0

    @Before
    fun setUp() {
        // The Dern dialog windows hide other apps' overlays, which needs the
        // permission core/ui's manifest declares; Robolectric grants nothing.
        shadowOf(ApplicationProvider.getApplicationContext<Application>())
            .grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
        model = ViewModelProvider.create(
            owner,
            viewModelFactory { initializer { PasskeysViewModel(harness.service) } },
        )[PasskeysViewModel::class]
        compose.setContent {
            DernTheme { PasskeysScreen(model, transfers = transfers, onOpenReceived = { opened++ }) }
        }
        awaitUntil("loaded the passkeys") { model.state.value.passkeys.isNotEmpty() && !model.state.value.loading }
    }

    @After
    fun clearStore() = owner.viewModelStore.clear()

    @Test
    fun anotherAppsPasskeysAreAskedForOnceAndThenSorted() {
        compose.onNodeWithTag(PasskeysTags.LIST).performScrollToNode(hasTestTag(PasskeysTags.TRANSFER))
        compose.onNodeWithTag(PasskeysTags.TRANSFER).performClick()
        assertEquals(1, transfers.starts)

        transfers.state.value = PasskeyTransferState.Waiting(37)
        awaitText("37 passkeys are waiting for a vault")
        compose.onNodeWithTag(PasskeysTags.TRANSFER).performClick()
        assertEquals("no second transfer over the first", 1, transfers.starts)
        assertEquals(1, opened)
    }

    private fun awaitText(text: String) = awaitUntil("showed \"$text\"") {
        compose.onAllNodes(hasText(text, substring = true), useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
    }

    /**
     * Waits for [condition], running the main looper each time: the
     * repository's calls finish on a background thread and resume the
     * ViewModel there, which the Compose clock alone does not run.
     */
    private fun awaitUntil(description: String, condition: () -> Boolean) {
        try {
            compose.waitUntil(5_000) {
                shadowOf(Looper.getMainLooper()).idle()
                condition()
            }
        } catch (e: Throwable) {
            throw AssertionError("never $description: ${model.state.value}, calls ${client.calls}", e)
        }
    }

    private fun awaitDialog(description: String, condition: (PasskeysDialog?) -> Boolean) =
        awaitUntil(description) { condition(model.state.value.dialog) }

    /** Every view of every window: each dialog has its own. */
    private fun allViews(): List<View> {
        val found = mutableListOf<View>()
        fun walk(view: View) {
            found += view
            if (view is ViewGroup) for (index in 0 until view.childCount) walk(view.getChildAt(index))
        }
        compose.runOnUiThread { rootViews().forEach(::walk) }
        return found
    }

    @Suppress("UNCHECKED_CAST")
    private fun rootViews(): List<View> {
        val global = Class.forName("android.view.WindowManagerGlobal")
        val instance = global.getMethod("getInstance").invoke(null)
        val field = global.getDeclaredField("mViews").apply { isAccessible = true }
        return (field.get(instance) as List<View>).toList()
    }

    private fun secretField(): DernSecretEditText {
        awaitUntil("showed a secret field") { allViews().any { it is DernSecretEditText } }
        return allViews().filterIsInstance<DernSecretEditText>().single()
    }

    private fun typeInto(field: DernSecretEditText, text: String) {
        compose.runOnUiThread { field.onCreateInputConnection(EditorInfo())!!.commitText(text, 1) }
        compose.waitForIdle()
    }

    /** Matches any node whose semantics, of any kind, mention the CXF marker. */
    private val mentionsTheExport = SemanticsMatcher("mentions the CXF export") { node ->
        node.config.toString().contains(CXF_MARKER) ||
            node.config.getOrNull(SemanticsProperties.Text)?.any { it.text.contains(CXF_MARKER) } == true ||
            node.config.getOrNull(SemanticsProperties.EditableText)?.text?.contains(CXF_MARKER) == true
    }

    private fun openExportReauthentication() {
        clickRow(PasskeysTags.EXPORT)
        compose.onNodeWithText(EXPORT_CONSEQUENCES.first()).assertExists()
        compose.onNodeWithText("Continue").assertIsNotEnabled()
        compose.onNodeWithText(RISK_ACKNOWLEDGEMENT_LABEL).performClick()
        compose.onNodeWithText("Continue").assertIsEnabled().performClick()
        awaitDialog("asked to re-authenticate the export") { it is PasskeysDialog.ReauthenticateExport }
    }

    private fun clickRow(tag: String) {
        compose.onNodeWithTag(PasskeysTags.LIST).performScrollToNode(hasTestTag(tag))
        compose.onNodeWithTag(tag).performClick()
    }

    @Test
    fun theExportCannotContinueUntilTheRiskBoxIsTicked() {
        clickRow(PasskeysTags.EXPORT)
        compose.onNodeWithText("Continue").assertIsNotEnabled().performClick()
        compose.waitForIdle()

        assertEquals(PasskeysDialog.ExportRisk, model.state.value.dialog)
        compose.onAllNodes(hasText("Choose file")).assertCountEquals(0)

        // Ticking and unticking leaves it disabled again.
        compose.onNodeWithText(RISK_ACKNOWLEDGEMENT_LABEL).performClick()
        compose.onNodeWithText("Continue").assertIsEnabled()
        compose.onNodeWithText(RISK_ACKNOWLEDGEMENT_LABEL).performClick()
        compose.onNodeWithText("Continue").assertIsNotEnabled()

        assertTrue(harness.documents.steps.isEmpty())
        assertFalse("beginReauth" in client.calls)
    }

    @Test
    fun anExportedCxfNeverEntersTheSemanticsTreeOrAnyView() {
        openExportReauthentication()
        typeInto(secretField(), CORRECT_PASSPHRASE)
        compose.onNodeWithText("Choose file").performClick()
        awaitUntil("exported") { model.state.value.message != null }
        // Without the shell's snackbar the message is at the top of the list, above the Export row.
        compose.onNodeWithTag(PasskeysTags.LIST).performScrollToNode(hasText("Passkeys exported", substring = true))

        assertEquals("the export went to the picked file", CXF_BODY, harness.documents.written!!.decodeToString())
        compose.onAllNodes(mentionsTheExport, useUnmergedTree = true).assertCountEquals(0)
        for (view in allViews()) {
            if (view is TextView) assertFalse(view.text.toString().contains(CXF_MARKER))
            assertFalse(view.contentDescription?.toString().orEmpty().contains(CXF_MARKER))
        }
        assertFalse(model.state.value.toString().contains(CXF_MARKER))
    }

    @Test
    fun deletingAsksForAConfirmationThenAReauthentication() {
        compose.onNodeWithContentDescription("Delete passkey for example.com").performClick()
        compose.onNodeWithText("Delete this passkey?").assertExists()
        assertFalse("deletePasskeyWithReauth" in client.calls)

        compose.onNodeWithText("Delete").performClick()
        awaitDialog("asked to re-authenticate the deletion") { it is PasskeysDialog.ReauthenticateDelete }
        compose.onNodeWithText("Delete a passkey").assertExists()
        assertFalse("confirming alone deletes nothing", "deletePasskeyWithReauth" in client.calls)
        compose.onNodeWithText("Delete").assertIsNotEnabled()

        typeInto(secretField(), CORRECT_PASSPHRASE)
        compose.onNodeWithText("Delete").assertIsEnabled().performClick()
        awaitText("Passkey deleted.")

        val deletion = client.calls.indexOf("deletePasskeyWithReauth")
        assertNotEquals(-1, deletion)
        assertTrue(client.calls.indexOf("completeReauth") in 0 until deletion)
        assertEquals(listOf("at:space/personal", "item-example.com-ada", "credential-example.com-ada"), client.deleted)
    }

    @Test
    fun theRowsShowTheAlgorithmBadge() {
        compose.onAllNodes(hasTestTag(PasskeysTags.LIST)).assertCountEquals(1)
        compose.onAllNodes(hasText("ML-DSA-65"), useUnmergedTree = true).assertCountEquals(2)
        compose.onAllNodes(hasContentDescription("Delete passkey for a.example")).assertCountEquals(1)
    }

    @Test
    fun thePasteFieldIsAMultiLineSecretFieldTheKeyboardCannotLearn() {
        clickRow(PasskeysTags.IMPORT)
        compose.onNodeWithText("Import passkeys").assertExists()

        val field = secretField()
        assertTrue(field.inputType and InputType.TYPE_TEXT_FLAG_MULTI_LINE != 0)
        assertTrue(field.inputType and InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS != 0)
        val editorInfo = EditorInfo()
        compose.runOnUiThread { field.onCreateInputConnection(editorInfo) }
        assertTrue(editorInfo.imeOptions and EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING != 0)

        typeInto(field, CXF_BODY)
        compose.onNodeWithText("Import").assertIsEnabled().performClick()
        awaitText("Imported 2 passkeys.")
        assertEquals(CXF_BODY, client.importedJson)
        compose.onAllNodes(mentionsTheExport, useUnmergedTree = true).assertCountEquals(0)
    }
}
