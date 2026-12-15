package academy.rawkode.dern.signin

import academy.rawkode.dern.data.SignInState
import academy.rawkode.dern.ui.text.DernSecretEditText
import academy.rawkode.dern.ui.text.SecretFieldMode
import academy.rawkode.dern.ui.theme.DernTheme
import android.app.Application
import android.text.InputType
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config

/**
 * The pending sign-in card: its callback field never lets the keyboard
 * learn the one-time code and is cleared once submitted.
 */
@RunWith(AndroidJUnit4::class)
@Config(application = Application::class)
class OAuthPendingCardTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val submitted = mutableListOf<String>()
    private var reopened = 0
    private var cancelled = 0

    private fun setCard() {
        compose.setContent {
            DernTheme {
                OAuthPendingCard(
                    onReopen = { reopened++ },
                    onCancel = { cancelled++ },
                    onSubmitCallback = { submitted += it },
                )
            }
        }
        compose.waitForIdle()
    }

    private fun callbackField(): DernSecretEditText {
        val found = mutableListOf<DernSecretEditText>()
        fun walk(view: View) {
            if (view is DernSecretEditText) found += view
            if (view is ViewGroup) for (index in 0 until view.childCount) walk(view.getChildAt(index))
        }
        walk(compose.activity.window.decorView)
        return found.single()
    }

    @Test
    fun theCallbackFieldTurnsKeyboardLearningAndSuggestionsOff() {
        setCard()
        val field = callbackField()
        assertEquals(SecretFieldMode.Technical, field.mode)

        val info = EditorInfo()
        compose.runOnUiThread { field.onCreateInputConnection(info) }

        assertTrue(info.imeOptions and EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING != 0)
        assertTrue(info.inputType and InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS != 0)
    }

    @Test
    fun theCallbackIsSubmittedOnceAndTheFieldCleared() {
        setCard()
        val field = callbackField()
        compose.onNodeWithText(SUBMIT_TEXT).assertIsNotEnabled()

        val callback = "http://127.0.0.1:53682/callback?code=one-time-code&state=abc"
        compose.runOnUiThread { field.onCreateInputConnection(EditorInfo())!!.commitText(callback, 1) }
        compose.waitForIdle()
        compose.onNodeWithText(SUBMIT_TEXT).performClick()
        compose.waitForIdle()

        assertEquals(listOf(callback), submitted)
        assertEquals("", field.text.toString())
        compose.onNodeWithText(SUBMIT_TEXT).assertIsNotEnabled()
    }

    @Test
    fun cancelAndReopenReachTheirActions() {
        setCard()

        compose.onNodeWithText(CANCEL_TEXT).performClick()
        compose.onNodeWithText(REOPEN_TEXT).performClick()

        assertEquals(1, cancelled)
        assertEquals(1, reopened)
    }

    @Test
    fun theCardShowsOnlyWhileASignInIsPending() {
        val state = SignInState()
        compose.setContent {
            DernTheme {
                PendingSignInCard(state = state, onReopen = {}, onCancel = {}, onSubmitCallback = {})
            }
        }
        compose.onNodeWithText(TITLE_TEXT).assertDoesNotExist()

        state.publish("https://pds.example/oauth/authorize")
        compose.waitForIdle()
        compose.onNodeWithText(TITLE_TEXT).assertExists()

        state.clear()
        compose.waitForIdle()
        compose.onNodeWithText(TITLE_TEXT).assertDoesNotExist()
    }
}
