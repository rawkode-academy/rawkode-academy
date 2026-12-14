package academy.rawkode.dern.autofill

import android.Manifest
import android.os.Looper
import android.text.InputType
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.view.inputmethod.EditorInfo
import android.widget.Button
import android.widget.EditText
import android.widget.TextView
import androidx.fragment.app.FragmentActivity
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/**
 * Inflates the real unlock sheet (the views every autofill and credential
 * sheet shows before the vault is open) and reads what its passphrase input
 * tells the keyboard, through the same `onCreateInputConnection` call an IME
 * makes.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class UnlockSheetTest {
    private class FakeUnlocker(override val usesDeviceKey: Boolean = false) : SheetUnlocker {
        val passphrases = mutableListOf<String>()
        var deviceKeyUnlocks = 0
        var unlockedCallbacks = 0
        var failure: Exception? = null

        override suspend fun unlockWithDeviceKey() {
            deviceKeyUnlocks += 1
            failure?.let { throw it }
        }

        override suspend fun unlockWithPassphrase(passphrase: String) {
            passphrases += passphrase
            failure?.let { throw it }
        }

        override fun onUnlocked() {
            unlockedCallbacks += 1
        }

        override fun describe(error: Exception): String = "described: ${error.message}"
    }

    private class Sheet(val activity: FragmentActivity, val scaffold: SheetScaffold)

    private fun inflateUnlockSheet(
        unlocker: SheetUnlocker,
        onUnlocked: () -> Unit = {},
    ): Sheet {
        // The module's manifest requests HIDE_OVERLAY_WINDOWS, which every
        // sheet window sets; the test application has to be granted it too.
        shadowOf(RuntimeEnvironment.getApplication()).grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
        val activity = Robolectric.buildActivity(FragmentActivity::class.java).setup().get()
        activity.hardenSheetWindow()
        val scaffold = SheetScaffold(activity) {}
        activity.setContentView(scaffold.root)
        renderUnlockSheet(
            scaffold = scaffold,
            unlocker = unlocker,
            scope = CoroutineScope(Dispatchers.Unconfined),
            reason = "Unlock to fill example.com",
            onUnlocked = onUnlocked,
        )
        shadowOf(Looper.getMainLooper()).idle()
        return Sheet(activity, scaffold)
    }

    @Test fun thePassphraseInputKeepsTheKeyboardFromLearningInEveryState() {
        val sheet = inflateUnlockSheet(FakeUnlocker())
        val passphrase = sheet.scaffold.root.descendants<EditText>().single()
        passphrase.setText("correct horse battery staple")

        assertKeyboardCannotLearn(passphrase, visible = false, state = "initial")

        val show = sheet.scaffold.root.buttonLabelled("Show")
        show.performClick()
        assertEquals("Hide", show.text.toString())
        assertKeyboardCannotLearn(passphrase, visible = true, state = "after the first Show")

        show.performClick()
        assertEquals("Show", show.text.toString())
        assertKeyboardCannotLearn(passphrase, visible = false, state = "after the second toggle")

        // The text survives the toggles, so only the configuration changed.
        assertEquals("correct horse battery staple", passphrase.text.toString())
    }

    @Test fun thePassphraseIsNeverSavedIntoTheInstanceState() {
        val sheet = inflateUnlockSheet(FakeUnlocker())
        val passphrase = sheet.scaffold.root.descendants<EditText>().single()
        assertFalse(passphrase.isSaveEnabled)
    }

    @Test fun noSheetInputIsSavedIntoTheInstanceState() {
        val activity = Robolectric.buildActivity(FragmentActivity::class.java).setup().get()
        val colors = SheetColors(activity)
        val loginName = labeledInput(activity, colors, "Username", initialValue = "alice")
        val password = labeledInput(activity, colors, "Password", isPassword = true)
        assertFalse(loginName.editText.isSaveEnabled)
        assertFalse(password.editText.isSaveEnabled)
    }

    @Test fun theSheetWindowAndRootAreHardened() {
        val sheet = inflateUnlockSheet(FakeUnlocker())
        val window = sheet.activity.window
        assertTrue(window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0)
        assertTrue(window.decorView.filterTouchesWhenObscured)
        assertTrue(window.decorView.isAccessibilityDataSensitive)
        assertTrue(sheet.scaffold.root.isAccessibilityDataSensitive)
        val passphrase = sheet.scaffold.root.descendants<EditText>().single()
        assertTrue(passphrase.isAccessibilityDataSensitive)
    }

    @Test fun submittingUnlocksClearsThePassphraseAndContinues() {
        val unlocker = FakeUnlocker()
        var continued = 0
        val sheet = inflateUnlockSheet(unlocker) { continued += 1 }
        val passphrase = sheet.scaffold.root.descendants<EditText>().single()
        val unlock = sheet.scaffold.root.buttonLabelled("Unlock")
        assertFalse(unlock.isEnabled)

        passphrase.setText("correct horse battery staple")
        assertTrue(unlock.isEnabled)
        unlock.performClick()

        assertEquals(listOf("correct horse battery staple"), unlocker.passphrases)
        assertEquals("", passphrase.text.toString())
        assertEquals(1, unlocker.unlockedCallbacks)
        assertEquals(1, continued)
    }

    @Test fun aFailedPassphraseUnlockShowsTheErrorAndDoesNotContinue() {
        val unlocker = FakeUnlocker().apply { failure = IllegalStateException("wrong passphrase") }
        var continued = 0
        val sheet = inflateUnlockSheet(unlocker) { continued += 1 }
        val passphrase = sheet.scaffold.root.descendants<EditText>().single()
        passphrase.setText("guess")
        sheet.scaffold.root.buttonLabelled("Unlock").performClick()

        assertEquals(0, unlocker.unlockedCallbacks)
        assertEquals(0, continued)
        assertNotNull(
            sheet.scaffold.root.descendants<TextView>()
                .firstOrNull { it.text.toString() == "described: wrong passphrase" && it.visibility == View.VISIBLE },
        )
    }

    @Test fun aDeviceKeyVaultPromptsForBiometricsWithoutATextInput() {
        val unlocker = FakeUnlocker(usesDeviceKey = true)
        var continued = 0
        val sheet = inflateUnlockSheet(unlocker) { continued += 1 }

        assertTrue(sheet.scaffold.root.descendants<EditText>().isEmpty())
        assertEquals(1, unlocker.deviceKeyUnlocks)
        assertEquals(1, unlocker.unlockedCallbacks)
        assertEquals(1, continued)
    }

    private fun assertKeyboardCannotLearn(input: EditText, visible: Boolean, state: String) {
        val editorInfo = EditorInfo()
        input.onCreateInputConnection(editorInfo)
        val variation = if (visible) {
            InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
        } else {
            InputType.TYPE_TEXT_VARIATION_PASSWORD
        }
        for ((source, imeOptions, inputType) in listOf(
            Triple("EditorInfo", editorInfo.imeOptions, editorInfo.inputType),
            Triple("EditText", input.imeOptions, input.inputType),
        )) {
            assertTrue(
                "$source $state: IME_FLAG_NO_PERSONALIZED_LEARNING",
                imeOptions and EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING != 0,
            )
            assertTrue(
                "$source $state: TYPE_TEXT_FLAG_NO_SUGGESTIONS",
                inputType and InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS != 0,
            )
            assertEquals("$source $state: variation", variation, inputType and InputType.TYPE_MASK_VARIATION)
            assertEquals(
                "$source $state: done action",
                EditorInfo.IME_ACTION_DONE,
                imeOptions and EditorInfo.IME_MASK_ACTION,
            )
        }
    }

    private inline fun <reified T : View> View.descendants(): List<T> = allViews(this).filterIsInstance<T>()

    private fun allViews(view: View): List<View> =
        if (view is ViewGroup) {
            listOf(view) + (0 until view.childCount).flatMap { allViews(view.getChildAt(it)) }
        } else {
            listOf(view)
        }

    private fun View.buttonLabelled(label: String): Button =
        descendants<Button>().single { it.text.toString() == label }
}
