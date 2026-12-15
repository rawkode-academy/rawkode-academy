package academy.rawkode.dern.ui.text

import android.app.Activity
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.os.Parcel
import android.text.InputType
import android.text.method.PasswordTransformationMethod
import android.view.ActionMode
import android.view.Menu
import android.view.MenuInflater
import android.view.View
import android.view.inputmethod.EditorInfo
import android.widget.PopupMenu
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric

/**
 * The View behind every secret field: keyboard flags in every mode, no
 * saved text, no copy path, still editable.
 */
@RunWith(AndroidJUnit4::class)
class DernSecretEditTextTest {
    private val activity: Activity = Robolectric.buildActivity(Activity::class.java).setup().get()

    private fun field(mode: SecretFieldMode = SecretFieldMode.Masked) = DernSecretEditText(activity).also {
        it.mode = mode
        activity.setContentView(it)
    }

    private fun editorInfo(field: DernSecretEditText) = EditorInfo().also { field.onCreateInputConnection(it) }

    private fun assertSecretImeFlags(info: EditorInfo) {
        assertTrue("no personalised learning", info.imeOptions and EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING != 0)
        assertTrue("no extract UI", info.imeOptions and EditorInfo.IME_FLAG_NO_EXTRACT_UI != 0)
        assertTrue("no suggestions", info.inputType and InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS != 0)
        assertEquals("no autocorrect", 0, info.inputType and InputType.TYPE_TEXT_FLAG_AUTO_CORRECT)
        assertEquals("no autocomplete", 0, info.inputType and InputType.TYPE_TEXT_FLAG_AUTO_COMPLETE)
    }

    @Test
    fun maskedFieldsAskForAPasswordWithoutLearningOrSuggestions() {
        val field = field(SecretFieldMode.Masked)
        val info = editorInfo(field)

        assertSecretImeFlags(info)
        assertEquals(
            InputType.TYPE_TEXT_VARIATION_PASSWORD,
            info.inputType and InputType.TYPE_MASK_VARIATION,
        )
        assertTrue(field.transformationMethod is PasswordTransformationMethod)
    }

    @Test
    fun revealedFieldsKeepTheFlagsAndShowTheText() {
        val field = field(SecretFieldMode.Masked)
        field.mode = SecretFieldMode.Revealed
        val info = editorInfo(field)

        assertSecretImeFlags(info)
        assertEquals(
            InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD,
            info.inputType and InputType.TYPE_MASK_VARIATION,
        )
        assertFalse(field.transformationMethod is PasswordTransformationMethod)

        field.mode = SecretFieldMode.Masked
        assertSecretImeFlags(editorInfo(field))
        assertTrue(field.transformationMethod is PasswordTransformationMethod)
    }

    @Test
    fun multilineFieldsAreMultiLineWithoutLearningOrSuggestions() {
        val field = field(SecretFieldMode.Multiline)
        val info = editorInfo(field)

        assertSecretImeFlags(info)
        assertTrue(info.inputType and InputType.TYPE_TEXT_FLAG_MULTI_LINE != 0)
        assertEquals(0, info.inputType and InputType.TYPE_MASK_VARIATION)
    }

    @Test
    fun technicalFieldsAreVisibleWithoutLearning() {
        val info = editorInfo(field(SecretFieldMode.Technical))

        assertSecretImeFlags(info)
        assertEquals(
            InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD,
            info.inputType and InputType.TYPE_MASK_VARIATION,
        )
    }

    @Test
    fun theNoLearningFlagSurvivesALaterInputTypeChange() {
        val field = field()
        field.inputType = InputType.TYPE_CLASS_TEXT
        field.imeOptions = EditorInfo.IME_ACTION_DONE

        val info = editorInfo(field)

        assertTrue(info.imeOptions and EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING != 0)
        assertTrue(info.imeOptions and EditorInfo.IME_FLAG_NO_EXTRACT_UI != 0)
    }

    @Test
    fun theFieldStaysFocusableAndEditableInEveryMode() {
        for (mode in SecretFieldMode.entries) {
            val field = field(mode)
            assertTrue("$mode focusable", field.isFocusable && field.isFocusableInTouchMode)
            assertTrue("$mode takes focus", field.requestFocus())
            assertTrue("$mode is a text editor", field.onCheckIsTextEditor())

            val connection = field.onCreateInputConnection(EditorInfo())!!
            connection.commitText("abc", 1)

            assertEquals("$mode accepts keyboard input", 3, field.text.length)
            field.wipe()
        }
    }

    @Test
    fun keyboardInputCountsAsSessionActivity() {
        val field = field()
        var reports = 0
        field.sessionActivity = academy.rawkode.dern.ui.secure.SessionActivity { reports++ }

        field.onCreateInputConnection(EditorInfo())!!.commitText("a", 1)
        field.onCreateInputConnection(EditorInfo())!!.commitText("b", 1)

        assertEquals(2, reports)
        field.wipe()
        assertEquals("wiping is not user activity", 2, reports)
    }

    @Test
    fun theTextIsNeverWrittenToSavedState() {
        val secret = "hunter2-correct-horse"
        val controller = Robolectric.buildActivity(Activity::class.java).setup()
        val field = DernSecretEditText(controller.get())
        field.id = View.generateViewId()
        field.mode = SecretFieldMode.Revealed
        controller.get().setContentView(field)
        field.setText(secret)
        field.setSelection(3, 8)

        assertFalse(field.isSaveEnabled)
        assertFalse(field.freezesText)
        assertSame(View.BaseSavedState.EMPTY_STATE, field.onSaveInstanceState())

        val state = Bundle()
        controller.saveInstanceState(state)
        assertFalse(marshalled(state).contains(secret))
        assertFalse(marshalled(state).contains("hunter2"))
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

    @Test
    fun theSelectionMenuOffersOnlyPasteAndSelectAll() {
        val field = field(SecretFieldMode.Multiline)
        for (callback in listOf(field.customSelectionActionModeCallback, field.customInsertionActionModeCallback)) {
            val menu = fullTextMenu(field)
            callback.onCreateActionMode(StubActionMode, menu)
            assertEquals(
                setOf(android.R.id.paste, android.R.id.pasteAsPlainText, android.R.id.selectAll),
                menuIds(menu),
            )

            val prepared = fullTextMenu(field)
            callback.onPrepareActionMode(StubActionMode, prepared)
            assertEquals(
                setOf(android.R.id.paste, android.R.id.pasteAsPlainText, android.R.id.selectAll),
                menuIds(prepared),
            )
        }
    }

    @Test
    fun copyCutAndShareAreRefusedEvenWhenAKeyboardAsks() {
        val field = field(SecretFieldMode.Multiline)
        field.setText("a secret note")
        field.selectAll()

        assertFalse(field.onTextContextMenuItem(android.R.id.copy))
        assertFalse(field.onTextContextMenuItem(android.R.id.cut))
        assertFalse(field.onTextContextMenuItem(android.R.id.shareText))
        // A keyboard's context-menu action goes through the same path.
        field.onCreateInputConnection(EditorInfo())!!.performContextMenuAction(android.R.id.copy)

        val clipboard = activity.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        assertFalse(clipboard.hasPrimaryClip())
        assertEquals("a secret note", field.text.toString())
    }

    @Test
    fun theFieldIsHardened() {
        val field = field()

        assertEquals(View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS, field.importantForAutofill)
        assertTrue(field.filterTouchesWhenObscured)
        assertTrue(field.isAccessibilityDataSensitive)
    }

    @Test
    fun theValueComesOutAsASecretInputAndWipeEmptiesTheField() {
        val field = field()
        field.setText("passphrase")

        val secret = field.readSecret()
        assertEquals("passphrase", secret.use { String(it) })
        assertTrue(secret.isWiped)
        assertEquals("the field keeps its value until it is wiped", 10, field.text.length)

        field.wipe()
        assertEquals(0, field.text.length)
        assertTrue(field.readSecret().isEmpty)
    }

    private fun fullTextMenu(anchor: View): Menu {
        val menu = PopupMenu(activity, anchor).menu
        for (id in listOf(
            android.R.id.cut,
            android.R.id.copy,
            android.R.id.paste,
            android.R.id.pasteAsPlainText,
            android.R.id.selectAll,
            android.R.id.shareText,
            android.R.id.autofill,
            android.R.id.textAssist,
            android.R.id.replaceText,
        )) {
            menu.add(Menu.NONE, id, Menu.NONE, "item $id")
        }
        // What TextView adds for "Translate" and other process-text apps.
        menu.add(Menu.NONE, Menu.NONE, Menu.NONE, "Translate").intent =
            Intent(Intent.ACTION_PROCESS_TEXT).setType("text/plain")
        menu.add(Menu.NONE, Menu.NONE, Menu.NONE, "Replace with Dern").intent =
            Intent(Intent.ACTION_PROCESS_TEXT).setType("text/plain")
        return menu
    }

    private fun menuIds(menu: Menu): Set<Int> = (0 until menu.size()).map { menu.getItem(it).itemId }.toSet()

    private object StubActionMode : ActionMode() {
        override fun setTitle(title: CharSequence?) = Unit
        override fun setTitle(resId: Int) = Unit
        override fun setSubtitle(subtitle: CharSequence?) = Unit
        override fun setSubtitle(resId: Int) = Unit
        override fun setCustomView(view: View?) = Unit
        override fun invalidate() = Unit
        override fun finish() = Unit
        override fun getMenu(): Menu? = null
        override fun getTitle(): CharSequence? = null
        override fun getSubtitle(): CharSequence? = null
        override fun getCustomView(): View? = null
        override fun getMenuInflater(): MenuInflater? = null
    }

    @Test
    fun anEmptyFieldReadsAsAnEmptySecret() {
        assertTrue(field().readSecret().isEmpty)
    }
}
