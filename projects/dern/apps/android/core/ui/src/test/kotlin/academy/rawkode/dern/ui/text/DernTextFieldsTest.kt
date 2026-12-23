package academy.rawkode.dern.ui.text

import academy.rawkode.dern.ui.secure.LocalSessionActivity
import academy.rawkode.dern.ui.secure.LocalWindowProtection
import academy.rawkode.dern.ui.secure.SessionActivity
import academy.rawkode.dern.ui.secure.WindowProtection
import academy.rawkode.dern.ui.theme.DernTheme
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.lifecycle.Lifecycle
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** The Compose text fields and the secret value display. */
@RunWith(AndroidJUnit4::class)
class DernTextFieldsTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private var protection by mutableStateOf(WindowProtection())
    private var activityReports = 0

    private fun setContent(content: @Composable () -> Unit) {
        compose.setContent {
            DernTheme {
                CompositionLocalProvider(
                    LocalWindowProtection provides protection,
                    LocalSessionActivity provides SessionActivity { activityReports++ },
                ) { content() }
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

    private fun typeInto(field: DernSecretEditText, text: String) {
        compose.runOnUiThread { field.onCreateInputConnection(EditorInfo())!!.commitText(text, 1) }
        compose.waitForIdle()
    }

    @Test
    fun aSecretTextFieldKeepsItsValueInTheViewAndHandsItOutOnce() {
        val state = SecretFieldState()
        setContent { SecretTextField(state = state, label = "Passphrase") }
        val field = secretEditTexts().single()

        typeInto(field, "correct horse")

        assertEquals(13, state.length)
        assertEquals(SecretFieldMode.Masked, field.mode)
        assertEquals("correct horse", state.read().use { String(it) })
        assertTrue("keystrokes count as activity", activityReports > 0)
    }

    @Test
    fun everyEditMovesTheRevisionEvenWhenTheLengthStaysTheSame() {
        val state = SecretFieldState()
        setContent { SecretTextField(state = state, label = "Passphrase") }
        val field = secretEditTexts().single()
        typeInto(field, "a")
        val afterTyping = state.revision

        compose.runOnUiThread { field.text.replace(0, 1, "b") }
        compose.waitForIdle()

        assertEquals(1, state.length)
        assertTrue("a same-length edit is still an edit", state.revision > afterTyping)
    }

    @Test
    fun showAndHideKeepTheKeyboardFlagsAndALockMasksAgain() {
        val state = SecretFieldState()
        setContent { SecretTextField(state = state, label = "Passphrase") }
        val field = secretEditTexts().single()

        compose.onNodeWithContentDescription("Show").performClick()
        compose.waitForIdle()
        assertEquals(SecretFieldMode.Revealed, field.mode)
        val info = EditorInfo().also { field.onCreateInputConnection(it) }
        assertTrue(info.imeOptions and EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING != 0)

        protection = WindowProtection(lockEpoch = 1)
        compose.waitForIdle()
        assertEquals(SecretFieldMode.Masked, field.mode)
    }

    @Test
    fun stoppingTheAppMasksARevealedField() {
        val state = SecretFieldState()
        setContent { SecretTextField(state = state, label = "Passphrase") }
        val field = secretEditTexts().single()
        compose.onNodeWithContentDescription("Show").performClick()
        compose.waitForIdle()
        assertEquals(SecretFieldMode.Revealed, field.mode)

        compose.activityRule.scenario.moveToState(Lifecycle.State.CREATED)
        compose.activityRule.scenario.moveToState(Lifecycle.State.RESUMED)
        compose.waitForIdle()

        assertEquals(SecretFieldMode.Masked, field.mode)
    }

    @Test
    fun aSecretFieldIsWipedWhenItLeavesTheComposition() {
        val state = SecretFieldState()
        var shown by mutableStateOf(true)
        setContent { if (shown) SecretTextField(state = state, label = "Passphrase") }
        val field = secretEditTexts().single()
        typeInto(field, "hunter2")

        shown = false
        compose.waitForIdle()

        assertEquals(0, field.text.length)
        assertTrue(state.isEmpty)
        assertTrue(state.read().isEmpty)
    }

    @Test
    fun aKeptStateHoldsItsValueWhileTheFieldIsHiddenAndRefillsTheNextOne() {
        val state = SecretFieldState(keepWhileHidden = true)
        var shown by mutableStateOf(true)
        setContent { if (shown) SecretTextField(state = state, label = "Password") }
        val first = secretEditTexts().single()
        typeInto(first, "hunter2")

        shown = false
        compose.waitForIdle()
        assertEquals("the hidden field is wiped", 0, first.text.length)
        assertEquals(7, state.length)
        assertEquals("hunter2", state.read().use { String(it) })

        shown = true
        compose.waitForIdle()
        val second = secretEditTexts().single()
        assertEquals("hunter2", second.text.toString())

        state.clear()
        compose.waitForIdle()
        assertEquals(0, second.text.length)
        assertTrue(state.read().isEmpty)
    }

    @Test
    fun aReplacedValueIsNotAnEditButTypingIs() {
        val state = SecretFieldState(keepWhileHidden = true)
        state.replace("from the vault")
        assertEquals(14, state.length)
        setContent { SecretTextField(state = state, label = "Password") }
        val field = secretEditTexts().single()
        assertEquals("from the vault", field.text.toString())
        assertEquals(SecretFieldMode.Masked, field.mode)
        val beforeTyping = activityReports

        compose.runOnUiThread { state.replace("generated") }
        compose.waitForIdle()
        assertEquals("generated", field.text.toString())
        assertFalse("a replaced value is not the user's edit", state.edited)
        assertEquals("a replaced value is not activity", beforeTyping, activityReports)

        typeInto(field, "!")
        assertTrue(state.edited)
    }

    @Test
    fun anUnkeptStateDropsAValueSetBeforeItsFieldExists() {
        val state = SecretFieldState()
        state.replace("never shown")
        assertTrue(state.read().isEmpty)
    }

    @Test
    fun aMultilineSecretFieldIsUnmaskedWithoutAShowButton() {
        val state = SecretFieldState()
        setContent { SecretTextField(state = state, label = "Notes", multiline = true) }

        assertEquals(SecretFieldMode.Multiline, secretEditTexts().single().mode)
        compose.onNodeWithContentDescription("Show").assertDoesNotExist()
    }

    @Test
    fun aNoLearningTechnicalFieldUsesTheEditTextPath() {
        var value by mutableStateOf("")
        setContent {
            TechnicalTextField(value = value, onValueChange = { value = it }, label = "Pairing ticket", noLearning = true)
        }
        val field = secretEditTexts().single()
        assertEquals(SecretFieldMode.Technical, field.mode)

        typeInto(field, "dern-ticket")

        assertEquals("dern-ticket", value)
        assertTrue(activityReports > 0)

        val afterTyping = activityReports
        value = "replaced"
        compose.waitForIdle()
        assertEquals("replaced", field.text.toString())
        assertEquals("a state change is not user activity", afterTyping, activityReports)
        assertEquals("replaced", value)
    }

    @Test
    fun composeTextFieldsReportKeystrokesAndTechnicalOnesTurnAutocorrectOff() {
        var title by mutableStateOf("")
        var handle by mutableStateOf("")
        setContent {
            Column {
                DernTextField(value = title, onValueChange = { title = it }, label = "Title")
                TechnicalTextField(value = handle, onValueChange = { handle = it }, label = "Handle")
            }
        }

        compose.onNodeWithText("Title").performTextInput("Bank")
        val afterTitle = activityReports
        compose.onNodeWithText("Handle").performTextInput("alice.test")

        assertEquals("Bank", title)
        assertEquals("alice.test", handle)
        assertTrue(afterTitle > 0)
        assertTrue(activityReports > afterTitle)
        val options = technicalKeyboardOptions(androidx.compose.ui.text.input.KeyboardType.Uri)
        assertEquals(false, options.autoCorrectEnabled)
    }

    @Test
    fun aSecretValueIsMaskedWithPasswordSemanticsUntilRevealed() {
        setContent { SecretValueText(value = "s3cret-value", revealKey = "item/password") }

        compose.onNodeWithText("s3cret-value").assertDoesNotExist()
        compose.onNodeWithText(SECRET_MASK).assert(SemanticsMatcher.keyIsDefined(SemanticsProperties.Password))

        compose.onNodeWithContentDescription("Reveal").performClick()
        compose.onNodeWithText("s3cret-value")
            .assert(SemanticsMatcher.keyNotDefined(SemanticsProperties.Password))
        // Never selectable: no node offers the system copy action.
        compose.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsActions.CopyText)).assertCountEquals(0)
    }

    @Test
    fun aRevealedValueMasksAgainOnAnotherFieldOnStopAndOnLock() {
        var key by mutableStateOf("item-1/password")
        setContent { SecretValueText(value = "s3cret-value", revealKey = key) }
        fun reveal() {
            compose.onNodeWithContentDescription("Reveal").performClick()
            compose.onNodeWithText("s3cret-value").assertExists()
        }

        reveal()
        key = "item-2/password"
        compose.onNodeWithText("s3cret-value").assertDoesNotExist()

        reveal()
        compose.activityRule.scenario.moveToState(Lifecycle.State.CREATED)
        compose.activityRule.scenario.moveToState(Lifecycle.State.RESUMED)
        compose.onNodeWithText("s3cret-value").assertDoesNotExist()

        reveal()
        protection = WindowProtection(lockEpoch = 7)
        compose.onNodeWithText("s3cret-value").assertDoesNotExist()
    }

    @Test
    fun theCopyButtonCallsTheSensitiveCopyPath() {
        var copies = 0
        setContent { SecretValueText(value = "s3cret-value", revealKey = 1, onCopy = { copies++ }) }

        compose.onNodeWithContentDescription("Copy").performClick()

        assertEquals(1, copies)
    }

    @Test
    fun typedConfirmationMatchesOnlyTheExactValue() {
        val did = "did:plc:abc123"
        assertTrue(typedConfirmationMatches(did, did))
        assertFalse(typedConfirmationMatches(did, " $did"))
        assertFalse(typedConfirmationMatches(did, "DID:PLC:ABC123"))
        assertFalse(typedConfirmationMatches("", ""))

        var typed by mutableStateOf("")
        setContent { TypedConfirmationField(expected = did, value = typed, onValueChange = { typed = it }) }
        compose.onNodeWithText("Type $did to confirm").performTextInput("did:plc:wrong")
        compose.onNodeWithText("Does not match").assertExists()
    }
}
