package academy.rawkode.dern.transfer

import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.ui.reauthentication.RISK_ACKNOWLEDGEMENT_LABEL
import academy.rawkode.dern.ui.secure.LocalWindowProtection
import academy.rawkode.dern.ui.secure.WindowProtection
import academy.rawkode.dern.ui.text.DernSecretEditText
import academy.rawkode.dern.ui.theme.DernTheme
import android.Manifest
import android.app.Application
import android.text.InputType
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import androidx.activity.ComponentActivity
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf

/**
 * The screens over the view models: the export body never reaches the
 * semantics tree, exact CSV starts off, and the pasted import data is a
 * multi-line secret field the keyboard cannot learn from.
 */
@RunWith(AndroidJUnit4::class)
class TransferScreensTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val harness = TransferHarness()

    @Before
    fun grantOverlayHiding() {
        shadowOf(ApplicationProvider.getApplicationContext<Application>())
            .grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
    }

    private fun setContent(content: @Composable () -> Unit) {
        compose.setContent {
            DernTheme {
                CompositionLocalProvider(LocalWindowProtection provides WindowProtection()) { content() }
            }
        }
        compose.waitForIdle()
    }

    private fun secretEditTexts(): List<DernSecretEditText> {
        val found = mutableListOf<DernSecretEditText>()
        fun walk(view: View) {
            if (view is DernSecretEditText) found += view
            if (view is ViewGroup) for (index in 0 until view.childCount) walk(view.getChildAt(index))
        }
        walk(compose.activity.window.decorView)
        return found
    }

    @Test
    fun thePlaintextExportNeverPutsItsBodyInTheSemanticsTree() {
        val viewModel = PlaintextExportViewModel(harness.dependencies)
        setContent { PlaintextExportScreen(viewModel) }
        compose.onNodeWithTag(TransferTags.EXACT_CSV).assertIsOff()

        compose.onNodeWithTag(TransferTags.PLAINTEXT_EXPORT).performScrollTo().performClick()
        compose.onNodeWithText(RISK_ACKNOWLEDGEMENT_LABEL).performClick()
        compose.onNodeWithText("Choose file").performClick()
        compose.waitForIdle()
        // A device-key user only presses Continue before the system prompt.
        compose.onNodeWithText("Continue").performClick()
        compose.waitForIdle()

        assertEquals(listOf("pick", "method", "reauthenticate", "plaintext", "write"), harness.steps.all)
        assertEquals(false, harness.operations.exactCsvSeen)
        compose.onNodeWithText("Export saved", substring = true).assertExists()
        compose.onAllNodesWithText("correct-horse", substring = true, useUnmergedTree = true).assertCountEquals(0)
        compose.onAllNodesWithText("name,password", substring = true, useUnmergedTree = true).assertCountEquals(0)
    }

    @Test
    fun aFailedPlaintextExportShowsItsErrorOnTheScreen() {
        harness.operations.failure = DernFailure.Failed("Re-authentication failed.")
        val viewModel = PlaintextExportViewModel(harness.dependencies)
        setContent { PlaintextExportScreen(viewModel) }

        compose.onNodeWithTag(TransferTags.PLAINTEXT_EXPORT).performScrollTo().performClick()
        compose.onNodeWithText(RISK_ACKNOWLEDGEMENT_LABEL).performClick()
        compose.onNodeWithText("Choose file").performClick()
        compose.waitForIdle()
        compose.onNodeWithText("Continue").performClick()
        compose.waitForIdle()

        compose.onNodeWithText("Re-authentication failed.").assertExists()
        assertTrue(harness.documents.deleted)
    }

    @Test
    fun thePastedImportDataFieldHasNoLearningOrSuggestions() {
        val viewModel = ImportViewModel(harness.dependencies)
        setContent { ImportScreen(viewModel) }

        val field = secretEditTexts().single()
        val info = EditorInfo().also { field.onCreateInputConnection(it) }
        assertTrue(info.imeOptions and EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING != 0)
        assertTrue(info.inputType and InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS != 0)
        assertTrue(info.inputType and InputType.TYPE_TEXT_FLAG_MULTI_LINE != 0)
    }

    @Test
    fun theHubOpensEachScreen() {
        val opened = mutableListOf<DernRoute>()
        setContent { TransferHubScreen { opened += it } }

        compose.onNodeWithText("Import").performClick()
        compose.onNodeWithText("Encrypted backup").performClick()
        compose.onNodeWithText("Export passwords").performClick()

        assertEquals(
            listOf(
                DernRoute.Import,
                DernRoute.Backup,
                DernRoute.PlaintextExport,
            ),
            opened,
        )
    }
}
