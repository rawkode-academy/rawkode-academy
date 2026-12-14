package academy.rawkode.dern.autofill

import android.app.AlertDialog
import android.content.Context
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.text.Editable
import android.text.TextWatcher
import android.text.method.PasswordTransformationMethod
import android.util.TypedValue
import android.view.Gravity
import android.view.KeyEvent
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.view.inputmethod.EditorInfo
import android.widget.Button
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.TextView
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.fragment.app.FragmentActivity
import academy.rawkode.dern.AndroidKeystoreWrapper
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemField
import academy.rawkode.dern.core.ItemInput
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.keyringDir
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

internal fun FragmentActivity.hardenSheetWindow() {
    window.setFlags(
        WindowManager.LayoutParams.FLAG_SECURE,
        WindowManager.LayoutParams.FLAG_SECURE,
    )
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
        window.setHideOverlayWindows(true)
    }
    window.decorView.filterTouchesWhenObscured = true
    window.decorView.importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS
    WindowCompat.setDecorFitsSystemWindows(window, false)
}

internal fun messageOf(e: Exception): String = when (e) {
    is DernException.SessionExpired -> e.reason
    is DernException.Failed -> e.reason
    else -> e.message ?: e.toString()
}

/** Merges login credentials into an existing item (preserving TOTP, notes, and extra fields). */
internal fun mergeLoginItem(
    existing: ItemDetail?,
    name: String,
    username: String,
    password: String,
    url: String,
): ItemInput {
    if (existing == null) {
        val fields = buildList {
            if (username.isNotBlank()) add(ItemField("username", username, false))
            add(ItemField("password", password, false))
            if (url.isNotBlank()) add(ItemField("url", url, false))
        }
        return ItemInput(name = name, kind = "#Login", fields = fields, notes = null)
    }
    val preserved = existing.fields.filter { !it.derived }.associate { it.key to it.value }.toMutableMap()
    preserved["password"] = password
    if (username.isNotBlank()) {
        val userKey = listOf("username", "email", "user").firstOrNull { preserved.containsKey(it) } ?: "username"
        preserved[userKey] = username
    }
    if (url.isNotBlank() && preserved["url"].isNullOrBlank()) {
        preserved["url"] = url
    }
    return ItemInput(
        name = name,
        kind = existing.kind,
        fields = preserved.map { (k, v) -> ItemField(k, v, false) },
        notes = existing.notes,
    )
}

internal class SheetColors(context: Context) {
    private val night = (context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
        Configuration.UI_MODE_NIGHT_YES

    val scrim: Int = 0x52000000
    val surface: Int = if (night) 0xFF181D20.toInt() else 0xFFF6FAF8.toInt()
    val surfaceContainerLow: Int = if (night) 0xFF20262A.toInt() else 0xFFEAEFEC.toInt()
    val inputBg: Int = if (night) 0xFF0B0F12.toInt() else 0xFFFFFFFF.toInt()
    val primary: Int = if (night) 0xFF7DD3B8.toInt() else 0xFF006B56.toInt()
    val onPrimary: Int = if (night) 0xFF00382C.toInt() else 0xFFFFFFFF.toInt()
    val primaryContainer: Int = if (night) 0xFF005141.toInt() else 0xFFA0F2D6.toInt()
    val onPrimaryContainer: Int = if (night) 0xFFA0F2D6.toInt() else 0xFF002019.toInt()
    val secondaryContainer: Int = if (night) 0xFF334B44.toInt() else 0xFFCDE8DD.toInt()
    val onSecondaryContainer: Int = if (night) 0xFFCDE8DD.toInt() else 0xFF072019.toInt()
    val tertiaryContainer: Int = if (night) 0xFF284A5E.toInt() else 0xFFC5E7FF.toInt()
    val onTertiaryContainer: Int = if (night) 0xFFC5E7FF.toInt() else 0xFF001E2D.toInt()
    val onSurface: Int = if (night) 0xFFDEE4E1.toInt() else 0xFF171D1B.toInt()
    val onSurfaceVariant: Int = if (night) 0xFFBFC9C4.toInt() else 0xFF3F4945.toInt()
    val outline: Int = if (night) 0xFF3F4945.toInt() else 0xFFBFC9C4.toInt()
    val error: Int = if (night) 0xFFFFB4AB.toInt() else 0xFFBA1A1A.toInt()
    val errorContainer: Int = if (night) 0xFF93000A.toInt() else 0xFFFFDAD6.toInt()
    val onErrorContainer: Int = if (night) 0xFFFFDAD6.toInt() else 0xFF410002.toInt()

    val avatarPalette: List<Pair<Int, Int>> = listOf(
        primaryContainer to onPrimaryContainer,
        secondaryContainer to onSecondaryContainer,
        tertiaryContainer to onTertiaryContainer,
        surfaceContainerLow to onSurfaceVariant,
    )
}

internal fun dp(context: Context, value: Int): Int =
    TypedValue.applyDimension(
        TypedValue.COMPLEX_UNIT_DIP,
        value.toFloat(),
        context.resources.displayMetrics,
    ).toInt()

internal class MaxHeightScrollView(
    context: Context,
    private val maxHeightPx: Int,
) : ScrollView(context) {
    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val mode = MeasureSpec.getMode(heightMeasureSpec)
        val size = MeasureSpec.getSize(heightMeasureSpec)
        val capped = when (mode) {
            MeasureSpec.UNSPECIFIED -> MeasureSpec.makeMeasureSpec(maxHeightPx, MeasureSpec.AT_MOST)
            else -> MeasureSpec.makeMeasureSpec(minOf(size, maxHeightPx), mode)
        }
        super.onMeasure(widthMeasureSpec, capped)
    }
}

/**
 * Pure Android View bottom sheet container matching Dern's floating sheet UX
 * across autofill and Credential Manager activities.
 */
internal class SheetScaffold(
    val activity: FragmentActivity,
    private val onCancel: () -> Unit,
) {
    val colors = SheetColors(activity)
    val root = FrameLayout(activity)
    val content = LinearLayout(activity).apply {
        orientation = LinearLayout.VERTICAL
    }
    private val errorView = TextView(activity).apply {
        setTextColor(colors.error)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
        visibility = View.GONE
        setPadding(0, 0, 0, dp(activity, 8))
    }
    private val sheet = LinearLayout(activity).apply {
        orientation = LinearLayout.VERTICAL
        isClickable = true
        isFocusable = true
        val radius = dp(activity, 24).toFloat()
        background = GradientDrawable().apply {
            setColor(this@SheetScaffold.colors.surface)
            cornerRadii = floatArrayOf(radius, radius, radius, radius, 0f, 0f, 0f, 0f)
        }
        setPadding(dp(activity, 24), dp(activity, 12), dp(activity, 24), dp(activity, 16))
    }

    init {
        root.layoutParams = ViewGroup.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.MATCH_PARENT,
        )
        root.setOnClickListener { onCancel() }

        ViewCompat.setOnApplyWindowInsetsListener(root) { v, insets ->
            val bars = insets.getInsets(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.ime(),
            )
            v.setPadding(bars.left, bars.top, bars.right, bars.bottom)
            insets
        }

        // Drag handle pill
        val handle = View(activity).apply {
            background = GradientDrawable().apply {
                setColor(this@SheetScaffold.colors.outline)
                cornerRadius = dp(activity, 4).toFloat()
            }
        }
        sheet.addView(
            handle,
            LinearLayout.LayoutParams(dp(activity, 32), dp(activity, 4)).apply {
                gravity = Gravity.CENTER_HORIZONTAL
                bottomMargin = dp(activity, 12)
            },
        )
        sheet.addView(errorView)

        val maxBodyHeight = (activity.resources.displayMetrics.heightPixels * 0.68f).toInt()
            .coerceAtLeast(dp(activity, 260))
        val scroll = MaxHeightScrollView(activity, maxBodyHeight).apply {
            isFillViewport = false
            addView(
                content,
                FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                ),
            )
        }
        sheet.addView(
            scroll,
            LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            ),
        )

        val cancelRow = LinearLayout(activity).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.END
            setPadding(0, dp(activity, 8), 0, 0)
        }
        cancelRow.addView(textButton(activity, colors, "Cancel") { onCancel() })
        sheet.addView(
            cancelRow,
            LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            ),
        )

        root.addView(
            sheet,
            FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
                Gravity.BOTTOM,
            ),
        )
        setQuiet(true)
    }

    fun setQuiet(quiet: Boolean) {
        if (quiet) {
            root.setBackgroundColor(Color.TRANSPARENT)
            sheet.visibility = View.INVISIBLE
        } else {
            root.setBackgroundColor(colors.scrim)
            sheet.visibility = View.VISIBLE
        }
    }

    fun setError(message: String?) {
        if (message.isNullOrBlank()) {
            errorView.text = ""
            errorView.visibility = View.GONE
        } else {
            errorView.text = message
            errorView.visibility = View.VISIBLE
        }
    }

    fun showLoading(message: String? = null) {
        setQuiet(false)
        content.removeAllViews()
        val box = LinearLayout(activity).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_HORIZONTAL
            setPadding(0, dp(activity, 20), 0, dp(activity, 20))
        }
        box.addView(ProgressBar(activity))
        if (!message.isNullOrBlank()) {
            box.addView(
                subtitleText(activity, colors, message).apply {
                    gravity = Gravity.CENTER_HORIZONTAL
                    setPadding(0, dp(activity, 12), 0, 0)
                },
            )
        }
        content.addView(box)
    }

    fun showContent(build: (LinearLayout) -> Unit) {
        setQuiet(false)
        content.removeAllViews()
        build(content)
    }
}

internal fun titleText(context: Context, colors: SheetColors, text: String, errorColor: Boolean = false): TextView =
    TextView(context).apply {
        this.text = text
        setTextColor(if (errorColor) colors.error else colors.onSurface)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 20f)
        setTypeface(typeface, Typeface.BOLD)
        setPadding(0, 0, 0, dp(context, 4))
    }

internal fun subtitleText(context: Context, colors: SheetColors, text: String): TextView =
    TextView(context).apply {
        this.text = text
        setTextColor(colors.onSurfaceVariant)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
        setPadding(0, 0, 0, dp(context, 8))
    }

internal fun infoCard(context: Context, colors: SheetColors, isError: Boolean = false): LinearLayout =
    LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        background = GradientDrawable().apply {
            setColor(if (isError) colors.errorContainer else colors.surfaceContainerLow)
            cornerRadius = dp(context, 12).toFloat()
        }
        setPadding(dp(context, 12), dp(context, 12), dp(context, 12), dp(context, 12))
        layoutParams = LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.WRAP_CONTENT,
        ).apply {
            topMargin = dp(context, 4)
            bottomMargin = dp(context, 8)
        }
    }

internal fun itemAvatar(context: Context, colors: SheetColors, name: String, sizeDp: Int = 40): TextView {
    val (bg, fg) = colors.avatarPalette[Math.floorMod(name.lowercase().hashCode(), colors.avatarPalette.size)]
    val letter = name.trim().firstOrNull()?.uppercase() ?: "?"
    val sizePx = dp(context, sizeDp)
    return TextView(context).apply {
        text = letter
        setTextColor(fg)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, if (sizeDp >= 56) 22f else 16f)
        setTypeface(typeface, Typeface.BOLD)
        gravity = Gravity.CENTER
        background = GradientDrawable().apply {
            shape = GradientDrawable.OVAL
            setColor(bg)
        }
        layoutParams = LinearLayout.LayoutParams(sizePx, sizePx)
    }
}

internal fun primaryButton(
    context: Context,
    colors: SheetColors,
    label: String,
    fullWidth: Boolean = true,
    onClick: () -> Unit,
): Button = Button(context).apply {
    text = label
    isAllCaps = false
    setTextColor(colors.onPrimary)
    setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
    setTypeface(typeface, Typeface.BOLD)
    background = GradientDrawable().apply {
        setColor(colors.primary)
        cornerRadius = dp(context, 12).toFloat()
    }
    minimumHeight = dp(context, 48)
    setPadding(dp(context, 16), dp(context, 10), dp(context, 16), dp(context, 10))
    if (fullWidth) {
        layoutParams = LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.WRAP_CONTENT,
        ).apply {
            topMargin = dp(context, 6)
            bottomMargin = dp(context, 4)
        }
    }
    setOnClickListener { onClick() }
}

internal fun outlinedButton(
    context: Context,
    colors: SheetColors,
    label: String,
    fullWidth: Boolean = true,
    onClick: () -> Unit,
): Button = Button(context).apply {
    text = label
    isAllCaps = false
    setTextColor(colors.primary)
    setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
    background = GradientDrawable().apply {
        setColor(Color.TRANSPARENT)
        setStroke(dp(context, 1), colors.outline)
        cornerRadius = dp(context, 12).toFloat()
    }
    minimumHeight = dp(context, 48)
    setPadding(dp(context, 16), dp(context, 10), dp(context, 16), dp(context, 10))
    if (fullWidth) {
        layoutParams = LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.WRAP_CONTENT,
        ).apply {
            topMargin = dp(context, 4)
            bottomMargin = dp(context, 4)
        }
    }
    setOnClickListener { onClick() }
}

internal fun textButton(
    context: Context,
    colors: SheetColors,
    label: String,
    onClick: () -> Unit,
): Button = Button(context).apply {
    text = label
    isAllCaps = false
    setTextColor(colors.primary)
    setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
    setTypeface(typeface, Typeface.BOLD)
    setBackgroundColor(Color.TRANSPARENT)
    minimumHeight = dp(context, 40)
    minWidth = dp(context, 64)
    setPadding(dp(context, 12), dp(context, 6), dp(context, 12), dp(context, 6))
    setOnClickListener { onClick() }
}

internal fun chipButton(
    context: Context,
    colors: SheetColors,
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
): Button = Button(context).apply {
    text = label
    isAllCaps = false
    setTextColor(if (selected) colors.onPrimaryContainer else colors.onSurfaceVariant)
    setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
    background = GradientDrawable().apply {
        setColor(if (selected) colors.primaryContainer else Color.TRANSPARENT)
        if (!selected) setStroke(dp(context, 1), colors.outline)
        cornerRadius = dp(context, 16).toFloat()
    }
    minimumHeight = dp(context, 36)
    minHeight = dp(context, 36)
    setPadding(dp(context, 14), dp(context, 4), dp(context, 14), dp(context, 4))
    layoutParams = LinearLayout.LayoutParams(
        ViewGroup.LayoutParams.WRAP_CONTENT,
        ViewGroup.LayoutParams.WRAP_CONTENT,
    ).apply { marginEnd = dp(context, 8) }
    setOnClickListener { onClick() }
}

internal class InputFieldHandle(
    val container: LinearLayout,
    val editText: EditText,
    private val errorLabel: TextView,
) {
    fun setError(msg: String?) {
        if (msg.isNullOrBlank()) {
            errorLabel.text = ""
            errorLabel.visibility = View.GONE
        } else {
            errorLabel.text = msg
            errorLabel.visibility = View.VISIBLE
        }
    }
}

/**
 * Applies [sheetInputConfiguration]: the IME options (with
 * `IME_FLAG_NO_PERSONALIZED_LEARNING`) are set before the input type, because
 * changing the input type restarts the keyboard connection with the current
 * options; a password's transformation method follows its visibility.
 */
internal fun EditText.applySheetInputConfiguration(
    isPassword: Boolean,
    passwordVisible: Boolean,
    submitsOnDone: Boolean,
) {
    val configuration = sheetInputConfiguration(isPassword, passwordVisible, submitsOnDone)
    imeOptions = configuration.imeOptions
    inputType = configuration.inputType
    if (isPassword) {
        transformationMethod = if (passwordVisible) null else PasswordTransformationMethod.getInstance()
    }
}

internal fun labeledInput(
    context: Context,
    colors: SheetColors,
    label: String,
    initialValue: String = "",
    hint: String? = null,
    isPassword: Boolean = false,
    showRegenerate: Boolean = false,
    onRegenerate: (() -> String)? = null,
    onChanged: ((String) -> Unit)? = null,
    onDone: (() -> Unit)? = null,
): InputFieldHandle {
    val wrap = LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        layoutParams = LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.WRAP_CONTENT,
        ).apply {
            topMargin = dp(context, 4)
            bottomMargin = dp(context, 6)
        }
    }
    val labelView = TextView(context).apply {
        text = label
        setTextColor(colors.onSurfaceVariant)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
        setTypeface(typeface, Typeface.BOLD)
        setPadding(0, 0, 0, dp(context, 4))
    }
    wrap.addView(labelView)

    val row = LinearLayout(context).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        background = GradientDrawable().apply {
            setColor(colors.inputBg)
            setStroke(dp(context, 1), colors.outline)
            cornerRadius = dp(context, 10).toFloat()
        }
        setPadding(dp(context, 12), dp(context, 2), dp(context, 6), dp(context, 2))
    }

    var passwordVisible = false
    val edit = EditText(context).apply {
        setText(initialValue)
        hint?.let { this.hint = it }
        setHintTextColor(colors.onSurfaceVariant)
        setTextColor(colors.onSurface)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
        setBackgroundColor(Color.TRANSPARENT)
        isSingleLine = true
        importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO
        applySheetInputConfiguration(isPassword, passwordVisible = false, submitsOnDone = onDone != null)
        setPadding(0, dp(context, 10), dp(context, 6), dp(context, 10))
        addTextChangedListener(
            object : TextWatcher {
                override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
                override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
                override fun afterTextChanged(s: Editable?) {
                    onChanged?.invoke(s?.toString().orEmpty())
                }
            },
        )
        if (onDone != null) {
            setOnEditorActionListener { _, actionId, event ->
                if (actionId == EditorInfo.IME_ACTION_DONE ||
                    (event?.keyCode == KeyEvent.KEYCODE_ENTER && event.action == KeyEvent.ACTION_DOWN)
                ) {
                    onDone()
                    true
                } else {
                    false
                }
            }
        }
    }
    row.addView(
        edit,
        LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f),
    )

    if (isPassword) {
        val toggle = textButton(context, colors, "Show") {}
        toggle.setOnClickListener {
            passwordVisible = !passwordVisible
            val sel = edit.selectionEnd.coerceAtLeast(0)
            edit.applySheetInputConfiguration(
                isPassword = true,
                passwordVisible = passwordVisible,
                submitsOnDone = onDone != null,
            )
            toggle.text = if (passwordVisible) "Hide" else "Show"
            edit.setSelection(sel.coerceAtMost(edit.text?.length ?: 0))
        }
        row.addView(toggle)
    }

    if (showRegenerate && onRegenerate != null) {
        val regen = textButton(context, colors, "New") {
            val next = onRegenerate()
            edit.setText(next)
            edit.setSelection(next.length)
        }
        row.addView(regen)
    }

    wrap.addView(row)
    val err = TextView(context).apply {
        setTextColor(colors.error)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
        visibility = View.GONE
        setPadding(0, dp(context, 4), 0, 0)
    }
    wrap.addView(err)
    return InputFieldHandle(wrap, edit, err)
}

internal fun buildVaultPickerView(
    context: Context,
    colors: SheetColors,
    vaults: List<VaultSummary>,
    initialSelected: VaultSummary?,
    onPick: (VaultSummary) -> Unit,
): View {
    if (vaults.isEmpty()) {
        return subtitleText(context, colors, "You cannot write to any vault.")
    }
    var current = initialSelected
    val row = LinearLayout(context).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        setPadding(0, dp(context, 4), 0, dp(context, 4))
    }
    row.addView(
        TextView(context).apply {
            text = "Vault"
            setTextColor(colors.onSurface)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            setPadding(0, 0, dp(context, 12), 0)
        },
    )
    lateinit var btn: Button
    btn = outlinedButton(context, colors, current?.name ?: "Choose", fullWidth = false) {
        val names = vaults.map { it.name }.toTypedArray()
        val checked = vaults.indexOfFirst { it.reference == current?.reference }.coerceAtLeast(0)
        AlertDialog.Builder(context)
            .setTitle("Choose vault")
            .setSingleChoiceItems(names, checked) { dlg, which ->
                val picked = vaults[which]
                current = picked
                btn.text = picked.name
                onPick(picked)
                dlg.dismiss()
            }
            .setNegativeButton("Cancel", null)
            .show()
    }
    row.addView(btn)
    return row
}

internal fun buildListRowView(
    context: Context,
    colors: SheetColors,
    title: String,
    subtitle: String?,
    leading: View?,
    badgeText: String? = null,
    onClick: () -> Unit,
): View {
    val row = LinearLayout(context).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        background = GradientDrawable().apply {
            setColor(colors.surfaceContainerLow)
            cornerRadius = dp(context, 12).toFloat()
        }
        setPadding(dp(context, 12), dp(context, 10), dp(context, 12), dp(context, 10))
        layoutParams = LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.WRAP_CONTENT,
        ).apply {
            bottomMargin = dp(context, 8)
        }
        setOnClickListener { onClick() }
    }
    if (leading != null) {
        row.addView(leading)
    }
    val textCol = LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        val lp = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        if (leading != null) lp.marginStart = dp(context, 14)
        layoutParams = lp
    }
    textCol.addView(
        TextView(context).apply {
            text = title
            setTextColor(colors.onSurface)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            setTypeface(typeface, Typeface.BOLD)
            maxLines = 1
        },
    )
    if (!subtitle.isNullOrBlank()) {
        textCol.addView(
            TextView(context).apply {
                text = subtitle
                setTextColor(colors.onSurfaceVariant)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
                maxLines = 1
            },
        )
    }
    row.addView(textCol)
    if (!badgeText.isNullOrBlank()) {
        row.addView(
            TextView(context).apply {
                text = badgeText
                setTextColor(colors.error)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                setTypeface(typeface, Typeface.BOLD)
                setPadding(dp(context, 8), 0, 0, 0)
            },
        )
    }
    return row
}

internal fun renderUnlockSheet(
    scaffold: SheetScaffold,
    app: DernApplication,
    client: DernClient,
    scope: CoroutineScope,
    reason: String?,
    promptAutomatically: Boolean = true,
    onUnlocked: () -> Unit,
) {
    val activity = scaffold.activity
    val colors = scaffold.colors
    val method = runCatching { client.unlockMethod() }.getOrNull()
    var busy = false

    scaffold.setError(null)
    scaffold.showContent { container ->
        container.addView(titleText(activity, colors, "Unlock Dern"))
        if (!reason.isNullOrEmpty()) {
            container.addView(subtitleText(activity, colors, reason))
        }

        if (method == UnlockMethod.DEVICE_KEY) {
            val keys = AndroidKeystoreWrapper(activity, keyringDir(activity))
            val errorLabel = TextView(activity).apply {
                setTextColor(colors.error)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
                visibility = View.GONE
                setPadding(0, dp(activity, 4), 0, dp(activity, 6))
            }
            lateinit var unlockBtn: Button
            fun triggerBiometric() {
                if (busy) return
                busy = true
                unlockBtn.isEnabled = false
                errorLabel.visibility = View.GONE
                scope.launch {
                    try {
                        val raw = keys.unwrap()
                        try {
                            client.unlock(Protection.DeviceKey(raw))
                        } finally {
                            raw.fill(0)
                        }
                        app.onUnlocked()
                        LoginIndex.clear()
                        onUnlocked()
                    } catch (e: CancellationException) {
                        throw e
                    } catch (e: Exception) {
                        errorLabel.text = messageOf(e)
                        errorLabel.visibility = View.VISIBLE
                    } finally {
                        busy = false
                        unlockBtn.isEnabled = true
                    }
                }
            }
            unlockBtn = primaryButton(activity, colors, "Unlock with biometrics") {
                triggerBiometric()
            }
            container.addView(errorLabel)
            container.addView(unlockBtn)
            if (promptAutomatically) triggerBiometric()
        } else {
            lateinit var passphraseInput: InputFieldHandle
            lateinit var submitBtn: Button
            fun submit() {
                val pass = passphraseInput.editText.text?.toString().orEmpty()
                if (busy || pass.isEmpty()) return
                busy = true
                submitBtn.isEnabled = false
                passphraseInput.setError(null)
                scope.launch {
                    try {
                        client.unlock(Protection.Passphrase(pass))
                        passphraseInput.editText.setText("")
                        app.onUnlocked()
                        LoginIndex.clear()
                        onUnlocked()
                    } catch (e: CancellationException) {
                        throw e
                    } catch (e: Exception) {
                        passphraseInput.setError(messageOf(e))
                    } finally {
                        busy = false
                        submitBtn.isEnabled = passphraseInput.editText.text?.isNotEmpty() == true
                    }
                }
            }
            passphraseInput = labeledInput(
                context = activity,
                colors = colors,
                label = "Passphrase",
                isPassword = true,
                onChanged = { text ->
                    submitBtn.isEnabled = !busy && text.isNotEmpty()
                },
                onDone = { submit() },
            )
            submitBtn = primaryButton(activity, colors, "Unlock") { submit() }.apply {
                isEnabled = false
            }
            container.addView(passphraseInput.container)
            container.addView(submitBtn)
            passphraseInput.editText.post { passphraseInput.editText.requestFocus() }
        }
    }
}

/**
 * Asks before a secret field of [itemName] goes to [target], a site or app the
 * item is not saved for. Mirrors the login chooser's mismatch confirmation.
 */
internal fun renderSecretMismatchConfirm(
    scaffold: SheetScaffold,
    itemName: String,
    fieldLabel: String,
    target: String,
    onFill: () -> Unit,
    onBack: () -> Unit,
    confirmLabel: String = "Fill anyway",
) {
    val activity = scaffold.activity
    val colors = scaffold.colors
    scaffold.setError(null)
    scaffold.showContent { container ->
        container.addView(titleText(activity, colors, "Fill secret on another site or app?", errorColor = true))
        val box = infoCard(activity, colors, isError = true)
        box.addView(
            TextView(activity).apply {
                text = "\"$itemName\" is not saved for $target.\n\n" +
                    "Giving its $fieldLabel to the wrong site or app can expose it."
                setTextColor(colors.onErrorContainer)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            },
        )
        container.addView(box)
        container.addView(primaryButton(activity, colors, "Back") { onBack() })
        container.addView(outlinedButton(activity, colors, confirmLabel) { onFill() })
    }
}
