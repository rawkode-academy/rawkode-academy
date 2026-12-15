package academy.rawkode.dern.ui.text

import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.secure.SessionActivity
import android.annotation.SuppressLint
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Parcelable
import android.text.Editable
import android.text.TextWatcher
import android.view.ActionMode
import android.view.Menu
import android.view.MenuItem
import android.view.View
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.widget.EditText
import androidx.core.view.get
import androidx.core.view.size

/**
 * The platform `EditText` behind every Dern secret field. Compose's
 * `TextField` cannot turn off the keyboard's personalised learning, so
 * secrets are typed into this View instead. It:
 *
 * - sets the [SecretFieldMode]'s input type (no suggestions, masked or not)
 *   and forces [SECRET_IME_FLAGS] on every input connection, so no later
 *   input-type change can drop them;
 * - never writes its text to saved instance state (a `Bundle` can reach
 *   `system_server` and be persisted);
 * - is not autofillable and is sensitive to accessibility services (API 34+);
 * - offers no Copy, Cut, Share, Autofill, text-assist or process-text
 *   ("Translate") action, from the selection menu or from the keyboard, so
 *   the only way a secret reaches the clipboard is Dern's sensitive copy
 *   path. Paste and Select all stay;
 * - never calls `setTextIsSelectable`, which on an `EditText` turns off
 *   editing;
 * - reports every edit to [sessionActivity];
 * - hands its value out as a [SecretInput], never a `String`.
 */
@SuppressLint("ViewConstructor")
class DernSecretEditText(context: Context) : EditText(context) {
    /** Where edits are reported. Keystrokes from a soft keyboard never reach the activity's key dispatch. */
    var sessionActivity: SessionActivity = SessionActivity.None

    /** Called with the new length after every edit. Never sees the text. */
    var onLengthChanged: (Int) -> Unit = {}

    /** Called after every edit the user makes, never after a quiet replace or wipe. Never sees the text. */
    internal var onEdited: () -> Unit = {}

    /** Called after every edit of a [SecretFieldMode.Technical] field, which is not secret. */
    internal var onTechnicalTextChanged: ((String) -> Unit)? = null

    // True while the text changes for a reason other than the user typing.
    private var quiet = false

    /** The presentation. Changing it keeps the cursor and the forced IME flags. */
    var mode: SecretFieldMode = SecretFieldMode.Masked
        set(value) {
            if (field == value && initialised) return
            field = value
            applyMode()
        }

    private var initialised = false

    init {
        isSaveEnabled = false
        freezesText = false
        importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS
        filterTouchesWhenObscured = true
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            setAccessibilityDataSensitive(View.ACCESSIBILITY_DATA_SENSITIVE_YES)
        }
        customSelectionActionModeCallback = SafeTextActions
        customInsertionActionModeCallback = SafeTextActions
        addTextChangedListener(
            object : TextWatcher {
                override fun beforeTextChanged(text: CharSequence?, start: Int, count: Int, after: Int) = Unit

                override fun onTextChanged(text: CharSequence?, start: Int, before: Int, count: Int) = Unit

                override fun afterTextChanged(editable: Editable) {
                    onLengthChanged(editable.length)
                    if (quiet) return
                    sessionActivity.recordActivity()
                    onEdited()
                    onTechnicalTextChanged?.invoke(editable.toString())
                }
            },
        )
        applyMode()
        initialised = true
    }

    private fun applyMode() {
        val start = selectionStart
        val end = selectionEnd
        // A new transformation sets the same text again, which is neither
        // the user's edit nor activity.
        quietly {
            // setInputType also picks single or multiple lines and the password
            // transformation. Never call setSingleLine here: it replaces the
            // password transformation and would show a masked secret.
            inputType = secretInputType(mode)
            imeOptions = imeOptions or SECRET_IME_FLAGS
            if (mode == SecretFieldMode.Multiline) {
                minLines = 3
                maxLines = 12
            }
        }
        val length = text?.length ?: 0
        if (start in 0..length && end in 0..length) setSelection(start, end)
    }

    override fun onCreateInputConnection(outAttrs: EditorInfo): InputConnection? {
        val connection = super.onCreateInputConnection(outAttrs)
        outAttrs.imeOptions = outAttrs.imeOptions or SECRET_IME_FLAGS
        return connection
    }

    /** EditText always freezes its text into saved state; a secret field never does. */
    override fun getFreezesText(): Boolean = false

    override fun onSaveInstanceState(): Parcelable? {
        // The superclass must run (View checks it), but its state can hold
        // the text and the selection, so none of it is returned.
        super.onSaveInstanceState()
        return BaseSavedState.EMPTY_STATE
    }

    /**
     * Refuses Copy, Cut, Share, Autofill and text assist however they are
     * asked for: the selection menu, or a keyboard's `performContextMenuAction`.
     */
    override fun onTextContextMenuItem(id: Int): Boolean {
        if (id in RefusedTextActions) return false
        return super.onTextContextMenuItem(id)
    }

    /**
     * The current value. The caller owns it and must wipe it (see
     * [SecretInput.use]); the field keeps its own copy until [wipe].
     */
    fun readSecret(): SecretInput {
        val editable = text ?: return SecretInput.empty()
        val characters = CharArray(editable.length)
        editable.getChars(0, editable.length, characters, 0)
        return SecretInput.adopt(characters)
    }

    /**
     * Overwrites the text with spaces, then empties it. Best effort: the
     * keyboard may hold its own copy.
     */
    fun wipe() {
        val editable = text ?: return
        quietly {
            if (editable.isNotEmpty()) {
                editable.replace(0, editable.length, " ".repeat(editable.length))
            }
            editable.clear()
        }
    }

    /**
     * Replaces the text of a [SecretFieldMode.Technical] field from its
     * state, without counting it as user activity or echoing it back.
     */
    internal fun replaceText(value: String) {
        quietly {
            setText(value)
            setSelection(value.length)
        }
    }

    /**
     * Replaces the text with [characters] (a value read from the vault or
     * generated by Rust) without counting it as user activity. The field
     * copies them; the caller wipes its array.
     */
    internal fun replaceSecret(characters: CharArray) {
        quietly {
            wipe()
            setText(characters, 0, characters.size)
            setSelection(characters.size)
        }
    }

    private inline fun quietly(block: () -> Unit) {
        val outer = quiet
        quiet = true
        try {
            block()
        } finally {
            quiet = outer
        }
    }

    internal companion object {
        /** Text actions a secret field refuses in every mode. */
        val RefusedTextActions: Set<Int> = buildSet {
            add(android.R.id.copy)
            add(android.R.id.cut)
            add(android.R.id.shareText)
            add(android.R.id.textAssist)
            add(android.R.id.autofill)
        }

        /** The only items the selection and insertion menus may show. */
        val AllowedMenuItems: Set<Int> = setOf(
            android.R.id.paste,
            android.R.id.pasteAsPlainText,
            android.R.id.selectAll,
        )

        /** Removes every item but [AllowedMenuItems], including process-text intents. */
        fun stripUnsafeTextActions(menu: Menu) {
            var index = 0
            while (index < menu.size) {
                val item = menu[index]
                if (item.isAllowed()) {
                    index++
                } else {
                    menu.removeItem(item.itemId)
                }
            }
        }

        private fun MenuItem.isAllowed(): Boolean =
            itemId in AllowedMenuItems && intent?.action != Intent.ACTION_PROCESS_TEXT
    }

    private object SafeTextActions : ActionMode.Callback {
        override fun onCreateActionMode(mode: ActionMode, menu: Menu): Boolean {
            stripUnsafeTextActions(menu)
            return true
        }

        override fun onPrepareActionMode(mode: ActionMode, menu: Menu): Boolean {
            stripUnsafeTextActions(menu)
            return true
        }

        override fun onActionItemClicked(mode: ActionMode, item: MenuItem): Boolean = false

        override fun onDestroyActionMode(mode: ActionMode) = Unit
    }
}
