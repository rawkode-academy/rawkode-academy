package academy.rawkode.dern.feature.generator

import academy.rawkode.dern.ui.secure.LocalSessionActivity
import academy.rawkode.dern.ui.secure.LocalWindowProtection
import academy.rawkode.dern.ui.secure.SessionActivity
import academy.rawkode.dern.ui.secure.WindowProtection
import academy.rawkode.dern.ui.text.DernSecretEditText
import academy.rawkode.dern.ui.text.SECRET_MASK
import academy.rawkode.dern.ui.text.SecretFieldMode
import academy.rawkode.dern.ui.theme.DernTheme
import android.Manifest
import android.app.Application
import android.text.InputType
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import android.view.inspector.WindowInspector
import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/**
 * The generator screen in a real Compose tree: nothing selectable, the
 * history masked, and the strength checker on the secret field's View
 * with the keyboard's learning off.
 */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(AndroidJUnit4::class)
@Config(sdk = [35])
class GeneratorScreenTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val fakes = GeneratorFakes()
    private val used = mutableListOf<String>()
    private lateinit var viewModel: GeneratorViewModel

    @Before
    fun setUp() {
        // The Dern sheets hide other apps' overlays; Robolectric grants nothing.
        shadowOf(ApplicationProvider.getApplicationContext<Application>())
            .grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
        Dispatchers.setMain(UnconfinedTestDispatcher())
        viewModel = GeneratorViewModel(fakes.dependencies)
        compose.setContent {
            DernTheme {
                CompositionLocalProvider(
                    LocalWindowProtection provides WindowProtection(),
                    LocalSessionActivity provides SessionActivity.None,
                ) {
                    val state by viewModel.state.collectAsState()
                    GeneratorScreen(state = state, onEvent = viewModel::onEvent, onUseInLogin = { used += it.value })
                }
            }
        }
        compose.waitForIdle()
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun secretEditTexts(): List<DernSecretEditText> {
        val found = mutableListOf<DernSecretEditText>()
        fun walk(view: View) {
            if (view is DernSecretEditText) found += view
            if (view is ViewGroup) for (index in 0 until view.childCount) walk(view.getChildAt(index))
        }
        // The checker is in a sheet, which has a window of its own.
        compose.runOnIdle { WindowInspector.getGlobalWindowViews().forEach(::walk) }
        return found
    }

    private fun openChecker() {
        compose.onNodeWithContentDescription(GeneratorTexts.ACTIONS).performClick()
        compose.onNodeWithText(GeneratorTexts.CHECK).performClick()
        compose.waitForIdle()
    }

    /** No node offers the system Copy action that selectable text would. */
    private fun assertNothingIsSelectable() {
        compose.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsActions.CopyText)).assertCountEquals(0)
    }

    @Test
    fun theOutputIsPlainTextThatCannotBeSelectedOrCopiedBySelection() {
        val output = viewModel.state.value.output!!.value
        compose.onNodeWithText(output).assertExists()

        assertNothingIsSelectable()
    }

    @Test
    fun anSshPrivateKeyIsMaskedAndThePublicKeyIsShown() {
        compose.onNodeWithText(GeneratorTexts.SSH_KEY).performScrollTo().performClick()
        compose.onNodeWithText(GeneratorKind.SshMldsa44Ed25519.label).performScrollTo().performClick()
        compose.waitForIdle()
        val output = viewModel.state.value.output!!

        compose.onAllNodes(hasText(output.value, substring = true)).assertCountEquals(0)
        compose.onNodeWithText(SECRET_MASK).assertExists()
        compose.onNodeWithText(output.publicKey!!).assertExists()
        assertNothingIsSelectable()
    }

    @Test
    fun theHistoryIsMaskedAndCopiedThroughTheSensitiveClipboard() {
        compose.onNodeWithContentDescription(GeneratorTexts.MAKE_ANOTHER).performScrollTo().performClick()
        compose.waitForIdle()
        val entry = viewModel.state.value.history.single()

        compose.onNodeWithContentDescription(GeneratorTexts.MAKE_ANOTHER).performScrollTo().performClick()
        compose.waitForIdle()
        // The first recorded value is now only in the history: never on screen.
        compose.onAllNodes(hasText(entry.value)).assertCountEquals(0)
        compose.onAllNodesWithText(SECRET_MASK)
            .assertCountEquals(2)
        compose.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsProperties.Password)).assertCountEquals(2)
        assertNothingIsSelectable()
    }

    @Test
    fun theCheckerIsASecretFieldThatKeepsTheKeyboardFromLearning() {
        openChecker()
        val field = secretEditTexts().single()

        for (mode in listOf(SecretFieldMode.Masked, SecretFieldMode.Revealed)) {
            if (field.mode != mode) {
                compose.onNodeWithContentDescription("Show").performClick()
                compose.waitForIdle()
            }
            assertEquals(mode, field.mode)
            val info = EditorInfo().also { field.onCreateInputConnection(it) }
            assertTrue("$mode: no personalised learning", info.imeOptions and EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING != 0)
            assertTrue("$mode: no suggestions", info.inputType and InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS != 0)
            assertTrue("$mode: still editable", field.isEnabled && field.isFocusable)
        }
        assertEquals(View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS, field.importantForAutofill)
    }

    @Test
    fun whatIsTypedIntoTheCheckerIsMeasuredInRustAndNeverSaved() {
        openChecker()
        val field = secretEditTexts().single()

        compose.runOnUiThread { field.onCreateInputConnection(EditorInfo())!!.commitText("hunter2", 1) }
        compose.waitForIdle()

        assertEquals("hunter2", fakes.source.measured.last())
        assertTrue(fakes.source.measuredInputs.last().isWiped)
        assertEquals(7.0, viewModel.state.value.checkedStrength!!.effectiveBits, 0.0)
        compose.onAllNodes(hasText("hunter2", substring = true)).assertCountEquals(0)

        assertTrue("the field never saves its text", !field.isSaveEnabled && !field.freezesText)
        assertEquals(View.BaseSavedState.EMPTY_STATE, field.onSaveInstanceState())
    }

    @Test
    fun onlyTheLatestValuesShowUntilAllAreAskedFor() {
        repeat(5) {
            compose.onNodeWithContentDescription(GeneratorTexts.MAKE_ANOTHER).performScrollTo().performClick()
            compose.waitForIdle()
        }
        compose.onAllNodesWithText(SECRET_MASK).assertCountEquals(3)

        compose.onNodeWithText(GeneratorTexts.SEE_ALL).performScrollTo().performClick()
        compose.waitForIdle()

        compose.onAllNodesWithText(SECRET_MASK).assertCountEquals(5)
    }

    @Test
    fun aPasswordCanStartANewLoginAndAPinCannot() {
        compose.onNodeWithText(GeneratorTexts.USE_IN_LOGIN).performScrollTo().performClick()
        assertEquals(listOf(viewModel.state.value.output!!.value), used)

        compose.onNodeWithText(GeneratorKind.Pin.label).performScrollTo().performClick()
        compose.waitForIdle()
        compose.onNodeWithText(GeneratorTexts.USE_IN_LOGIN).assertDoesNotExist()
    }
}
