package academy.rawkode.dern.feature.lock

import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.ui.secure.LocalSessionActivity
import academy.rawkode.dern.ui.secure.SessionActivity
import academy.rawkode.dern.ui.text.DernSecretEditText
import academy.rawkode.dern.ui.text.SecretFieldMode
import academy.rawkode.dern.ui.theme.DernTheme
import android.os.Bundle
import android.os.Parcel
import android.text.InputType
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The lock screen as the user sees it: Rust's message after a wrong
 * passphrase and an empty field, the passphrase field hardened in place,
 * the device-key button, and no way to sign in from here.
 */
@RunWith(AndroidJUnit4::class)
class LockScreenTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val source = FakeUnlockSource()
    private var unlockedCalls = 0

    private fun show() {
        compose.setContent {
            DernTheme {
                CompositionLocalProvider(LocalSessionActivity provides SessionActivity.None) {
                    LockRoute(source = source, onUnlocked = { unlockedCalls++ })
                }
            }
        }
        compose.waitForIdle()
    }

    private fun passphraseField(): DernSecretEditText {
        val found = mutableListOf<DernSecretEditText>()
        fun walk(view: View) {
            if (view is DernSecretEditText) found += view
            if (view is ViewGroup) for (index in 0 until view.childCount) walk(view.getChildAt(index))
        }
        walk(compose.activity.window.decorView)
        return found.single()
    }

    private fun type(text: String) {
        val field = passphraseField()
        compose.runOnUiThread { field.onCreateInputConnection(EditorInfo())!!.commitText(text, 1) }
        compose.waitForIdle()
    }

    private fun editorInfo(field: DernSecretEditText) = EditorInfo().also { field.onCreateInputConnection(it) }

    private fun assertNoLearningOrSuggestions(info: EditorInfo) {
        assertTrue("no personalised learning", info.imeOptions and EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING != 0)
        assertTrue("no extract UI", info.imeOptions and EditorInfo.IME_FLAG_NO_EXTRACT_UI != 0)
        assertTrue("no suggestions", info.inputType and InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS != 0)
        assertEquals("no autocorrect", 0, info.inputType and InputType.TYPE_TEXT_FLAG_AUTO_CORRECT)
        assertEquals("no autocomplete", 0, info.inputType and InputType.TYPE_TEXT_FLAG_AUTO_COMPLETE)
    }

    @Test
    fun aWrongPassphraseShowsRustsMessageAndClearsTheField() {
        show()
        type("wrong guess")

        compose.onNodeWithTag(LockTags.UNLOCK).performClick()
        compose.waitForIdle()

        assertEquals(listOf(UnlockMethod.PASSPHRASE to "wrong guess"), source.unlocks)
        compose.onNodeWithTag(LockTags.MESSAGE).assertTextEquals(FakeUnlockSource.WRONG_PASSPHRASE_TEXT)
        assertEquals("the field is empty", 0, passphraseField().text.length)
        assertTrue("the passphrase was wiped", source.inputs.single().isWiped)
        compose.onNodeWithTag(LockTags.UNLOCK).assertIsNotEnabled()
        assertEquals(0, unlockedCalls)
    }

    @Test
    fun theBackoffMessageIsShownAsRustWordsIt() {
        source.failure = DernFailure.Failed(FakeUnlockSource.BACKOFF_TEXT)
        show()
        type("another guess")

        compose.onNodeWithTag(LockTags.UNLOCK).performClick()
        compose.waitForIdle()

        compose.onNodeWithTag(LockTags.MESSAGE).assertTextEquals(FakeUnlockSource.BACKOFF_TEXT)
        assertEquals(0, passphraseField().text.length)
    }

    @Test
    fun theRightPassphraseUnlocksOnceAndLeavesNothingInTheField() {
        show()
        compose.onNodeWithTag(LockTags.UNLOCK).assertIsNotEnabled()
        type("correct horse")
        compose.onNodeWithTag(LockTags.UNLOCK).assertIsEnabled()

        compose.onNodeWithTag(LockTags.UNLOCK).performClick()
        compose.waitForIdle()

        assertEquals(1, unlockedCalls)
        assertEquals(0, passphraseField().text.length)
        compose.onNodeWithTag(LockTags.MESSAGE).assertDoesNotExist()
    }

    @Test
    fun thePassphraseFieldPassesTheSecretFieldChecksInPlace() {
        show()
        val field = passphraseField()

        // Masked: a password without learning, suggestions or autocorrect.
        assertEquals(SecretFieldMode.Masked, field.mode)
        var info = editorInfo(field)
        assertNoLearningOrSuggestions(info)
        assertEquals(InputType.TYPE_TEXT_VARIATION_PASSWORD, info.inputType and InputType.TYPE_MASK_VARIATION)

        // Shown: still no learning.
        compose.onNodeWithContentDescription("Show").performClick()
        compose.waitForIdle()
        assertEquals(SecretFieldMode.Revealed, field.mode)
        info = editorInfo(field)
        assertNoLearningOrSuggestions(info)
        assertEquals(InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD, info.inputType and InputType.TYPE_MASK_VARIATION)
        compose.onNodeWithContentDescription("Hide").performClick()
        compose.waitForIdle()
        assertNoLearningOrSuggestions(editorInfo(field))

        // Editable in place, and never in saved state or autofill.
        assertTrue(field.isFocusable && field.isFocusableInTouchMode && field.onCheckIsTextEditor())
        type("hunter2-correct-horse")
        assertEquals(21, field.text.length)
        assertFalse(field.isSaveEnabled)
        assertFalse(field.freezesText)
        assertSame(View.BaseSavedState.EMPTY_STATE, field.onSaveInstanceState())
        assertEquals(View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS, field.importantForAutofill)
        val saved = Bundle()
        compose.runOnUiThread {
            InstrumentationRegistry.getInstrumentation().callActivityOnSaveInstanceState(compose.activity, saved)
        }
        assertFalse(marshalled(saved).contains("hunter2"))
        // Copy and cut are refused.
        compose.runOnUiThread { field.selectAll() }
        assertFalse(field.onTextContextMenuItem(android.R.id.copy))
        assertFalse(field.onTextContextMenuItem(android.R.id.cut))
    }

    @Test
    fun aDeviceKeyKeyringOffersOnlyThePrompt() {
        source.method = UnlockMethod.DEVICE_KEY
        show()

        compose.onNodeWithTag(LockTags.PASSPHRASE).assertDoesNotExist()
        compose.onNodeWithTag(LockTags.DEVICE_KEY).performClick()
        compose.waitForIdle()

        assertEquals(listOf(UnlockMethod.DEVICE_KEY to null), source.unlocks)
        assertEquals(1, unlockedCalls)
    }

    @Test
    fun aRefusedPromptShowsItsMessageAndCanBeTriedAgain() {
        source.method = UnlockMethod.DEVICE_KEY
        source.deviceKeyOpens = false
        source.failure = DernFailure.Failed("Authentication was cancelled.")
        show()

        compose.onNodeWithTag(LockTags.DEVICE_KEY).performClick()
        compose.waitForIdle()

        compose.onNodeWithTag(LockTags.MESSAGE).assertTextEquals("Authentication was cancelled.")
        compose.onNodeWithTag(LockTags.DEVICE_KEY).assertIsEnabled()
        assertEquals(0, unlockedCalls)
    }

    private fun assertNoSignInAction() {
        compose.onAllNodes(hasText("Sign in", substring = true, ignoreCase = true)).assertCountEquals(0)
    }

    @Test
    fun thereIsNoSignInActionWithAPassphraseEvenAfterAnExpiredSignIn() {
        source.failure = DernFailure.SessionExpired("Your sign-in expired.")
        show()
        assertNoSignInAction()

        type("wrong guess")
        compose.onNodeWithTag(LockTags.UNLOCK).performClick()
        compose.waitForIdle()

        compose.onNodeWithTag(LockTags.MESSAGE).assertTextEquals("Your sign-in expired.")
        compose.onAllNodes(hasText("Sign in again", substring = true, ignoreCase = true)).assertCountEquals(0)
        compose.onAllNodes(hasClickAction() and hasText("Sign in", substring = true, ignoreCase = true))
            .assertCountEquals(0)
    }

    @Test
    fun thereIsNoSignInActionWithADeviceKey() {
        source.method = UnlockMethod.DEVICE_KEY
        show()
        assertNoSignInAction()
    }

    private fun marshalled(bundle: Bundle): String {
        val parcel = Parcel.obtain()
        try {
            parcel.writeBundle(bundle)
            return String(parcel.marshall(), Charsets.UTF_16LE) + String(parcel.marshall(), Charsets.UTF_8)
        } finally {
            parcel.recycle()
        }
    }
}
