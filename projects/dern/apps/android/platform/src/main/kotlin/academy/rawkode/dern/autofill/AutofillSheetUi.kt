package academy.rawkode.dern.autofill

import academy.rawkode.dern.ui.R as UiR
import academy.rawkode.dern.ui.icons.iconColors
import academy.rawkode.dern.ui.icons.monogram
import android.content.Context
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.text.Editable
import android.text.SpannableStringBuilder
import android.text.Spanned
import android.text.TextWatcher
import android.text.method.PasswordTransformationMethod
import android.text.style.ImageSpan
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
import androidx.annotation.DrawableRes
import androidx.annotation.RequiresApi
import androidx.core.content.res.ResourcesCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.fragment.app.FragmentActivity
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/**
 * Hardens a sheet window: no screenshots or recents thumbnail, no overlays
 * drawn over it, no touches taken while obscured, no autofill of its own
 * inputs and, on API 34 and later, no reading of its views by accessibility
 * services that are not accessibility tools.
 */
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
    window.decorView.markAccessibilityDataSensitive()
    WindowCompat.setDecorFitsSystemWindows(window, false)
}

/**
 * Restricts this view and its descendants to accessibility services that
 * declare themselves accessibility tools (API 34 and later; earlier releases
 * have no such restriction).
 */
internal fun View.markAccessibilityDataSensitive() {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
        setAccessibilityDataSensitive(View.ACCESSIBILITY_DATA_SENSITIVE_YES)
    }
}

/** The colours of one appearance of the sheets, as Material names them. */
private class SheetPalette(
    val surface: Int,
    val surfaceContainerLow: Int,
    val inputBg: Int,
    val primary: Int,
    val onPrimary: Int,
    val primaryContainer: Int,
    val onPrimaryContainer: Int,
    val secondaryContainer: Int,
    val onSecondaryContainer: Int,
    val onSurface: Int,
    val onSurfaceVariant: Int,
    val outline: Int,
)

/** The user's own colours, from their wallpaper (Material You). */
@RequiresApi(Build.VERSION_CODES.S)
private fun systemPalette(context: Context, night: Boolean): SheetPalette {
    fun pick(light: Int, dark: Int): Int = context.getColor(if (night) dark else light)
    return SheetPalette(
        surface = pick(android.R.color.system_neutral1_50, android.R.color.system_neutral1_900),
        surfaceContainerLow = pick(android.R.color.system_neutral1_100, android.R.color.system_neutral1_800),
        inputBg = pick(android.R.color.system_neutral1_0, android.R.color.system_neutral1_1000),
        primary = pick(android.R.color.system_accent1_600, android.R.color.system_accent1_200),
        onPrimary = pick(android.R.color.system_accent1_0, android.R.color.system_accent1_800),
        primaryContainer = pick(android.R.color.system_accent1_100, android.R.color.system_accent1_700),
        onPrimaryContainer = pick(android.R.color.system_accent1_900, android.R.color.system_accent1_100),
        secondaryContainer = pick(android.R.color.system_accent2_100, android.R.color.system_accent2_700),
        onSecondaryContainer = pick(android.R.color.system_accent2_900, android.R.color.system_accent2_100),
        onSurface = pick(android.R.color.system_neutral1_900, android.R.color.system_neutral1_100),
        onSurfaceVariant = pick(android.R.color.system_neutral2_700, android.R.color.system_neutral2_200),
        outline = pick(android.R.color.system_neutral2_200, android.R.color.system_neutral2_700),
    )
}

/** Dern's emerald and slate, where the system has no colours of its own (before Android 12). */
private fun dernPalette(night: Boolean): SheetPalette = if (night) {
    SheetPalette(
        surface = 0xFF181D20.toInt(),
        surfaceContainerLow = 0xFF20262A.toInt(),
        inputBg = 0xFF0B0F12.toInt(),
        primary = 0xFF7DD3B8.toInt(),
        onPrimary = 0xFF00382C.toInt(),
        primaryContainer = 0xFF005141.toInt(),
        onPrimaryContainer = 0xFFA0F2D6.toInt(),
        secondaryContainer = 0xFF334B43.toInt(),
        onSecondaryContainer = 0xFFCDE8DD.toInt(),
        onSurface = 0xFFDEE4E1.toInt(),
        onSurfaceVariant = 0xFFBFC9C4.toInt(),
        outline = 0xFF3F4945.toInt(),
    )
} else {
    SheetPalette(
        surface = 0xFFF6FAF8.toInt(),
        surfaceContainerLow = 0xFFEAEFEC.toInt(),
        inputBg = 0xFFFFFFFF.toInt(),
        primary = 0xFF006B56.toInt(),
        onPrimary = 0xFFFFFFFF.toInt(),
        primaryContainer = 0xFFA0F2D6.toInt(),
        onPrimaryContainer = 0xFF002019.toInt(),
        secondaryContainer = 0xFFCDE8DD.toInt(),
        onSecondaryContainer = 0xFF082019.toInt(),
        onSurface = 0xFF171D1B.toInt(),
        onSurfaceVariant = 0xFF3F4945.toInt(),
        outline = 0xFFBFC9C4.toInt(),
    )
}

internal class SheetColors(context: Context) {
    private val night = (context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
        Configuration.UI_MODE_NIGHT_YES
    private val palette =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) systemPalette(context, night) else dernPalette(night)

    val scrim: Int = 0x52000000
    val surface: Int = palette.surface
    val surfaceContainerLow: Int = palette.surfaceContainerLow
    val inputBg: Int = palette.inputBg
    val primary: Int = palette.primary
    val onPrimary: Int = palette.onPrimary
    val primaryContainer: Int = palette.primaryContainer
    val onPrimaryContainer: Int = palette.onPrimaryContainer
    val secondaryContainer: Int = palette.secondaryContainer
    val onSecondaryContainer: Int = palette.onSecondaryContainer
    val onSurface: Int = palette.onSurface
    val onSurfaceVariant: Int = palette.onSurfaceVariant
    val outline: Int = palette.outline

    // An error looks like one whatever the wallpaper is.
    val error: Int = if (night) 0xFFFFB4AB.toInt() else 0xFFBA1A1A.toInt()
    val errorContainer: Int = if (night) 0xFF93000A.toInt() else 0xFFFFDAD6.toInt()
    val onErrorContainer: Int = if (night) 0xFFFFDAD6.toInt() else 0xFF410002.toInt()

    /** The container and content colours of [name]'s tile, as the app draws it. */
    fun tile(name: String): Pair<Int, Int> = iconColors(name, primary, night)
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
    private val errorView = sheetText(activity).apply {
        setTextColor(colors.error)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
        visibility = View.GONE
        setPadding(0, 0, 0, dp(activity, 8))
    }
    private val cancelRow = LinearLayout(activity).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.END
        setPadding(0, dp(activity, 8), 0, 0)
    }
    private val sheet = LinearLayout(activity).apply {
        orientation = LinearLayout.VERTICAL
        isClickable = true
        isFocusable = true
        val radius = dp(activity, 28).toFloat()
        background = GradientDrawable().apply {
            setColor(this@SheetScaffold.colors.surface)
            cornerRadii = floatArrayOf(radius, radius, radius, radius, 0f, 0f, 0f, 0f)
        }
        setPadding(dp(activity, 20), dp(activity, 10), dp(activity, 20), dp(activity, 16))
    }

    init {
        root.layoutParams = ViewGroup.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.MATCH_PARENT,
        )
        root.setOnClickListener { onCancel() }
        // A sheet root is sensitive even when it is shown in a window that
        // hardenSheetWindow did not reach.
        root.markAccessibilityDataSensitive()

        ViewCompat.setOnApplyWindowInsetsListener(root) { v, insets ->
            val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars())
            val keyboard = insets.getInsets(WindowInsetsCompat.Type.ime()).bottom
            v.setPadding(bars.left, bars.top, bars.right, keyboard)
            // The sheet reaches the edge of the screen, and its content stays above the gesture bar.
            val gestures = (bars.bottom - keyboard).coerceAtLeast(0)
            sheet.setPadding(sheet.paddingLeft, sheet.paddingTop, sheet.paddingRight, dp(activity, 16) + gestures)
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

        cancelRow.addView(
            textButton(activity, colors, "Cancel") { onCancel() },
            // The word, not its button's margin, ends where the rows above it do.
            LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT)
                .apply { marginEnd = -dp(activity, 12) },
        )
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

    /** Whether Cancel stands under the sheet. Back and a tap beside the sheet leave it either way. */
    fun showCancel(shown: Boolean) {
        cancelRow.visibility = if (shown) View.VISIBLE else View.GONE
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
        showCancel(true)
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
        showCancel(true)
        content.removeAllViews()
        build(content)
    }
}

/** The app's own typeface, for a sheet's text. */
internal fun sheetTypeface(context: Context, bold: Boolean = false): Typeface? =
    ResourcesCompat.getFont(context, if (bold) UiR.font.hanken_grotesk_semibold else UiR.font.hanken_grotesk_regular)

/** An empty text of a sheet, in the app's typeface. */
internal fun sheetText(context: Context): TextView = TextView(context).apply { typeface = sheetTypeface(context) }

internal fun titleText(context: Context, colors: SheetColors, text: String, errorColor: Boolean = false): TextView =
    sheetText(context).apply {
        this.text = text
        setTextColor(if (errorColor) colors.error else colors.onSurface)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 20f)
        typeface = sheetTypeface(context, bold = true)
        setPadding(0, 0, 0, dp(context, 4))
    }

internal fun subtitleText(context: Context, colors: SheetColors, text: String): TextView =
    sheetText(context).apply {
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

/** How round an avatar is, as in the app: a share of its size. */
private const val AVATAR_CORNER = 0.3f

/** The tile of the item called [name], in the colours the app gives it. */
internal fun itemAvatar(
    context: Context,
    colors: SheetColors,
    name: String,
    sizeDp: Int = 40,
): TextView {
    val (bg, fg) = colors.tile(name)
    val sizePx = dp(context, sizeDp)
    return sheetText(context).apply {
        text = monogram(name)
        setTextColor(fg)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, if (sizeDp >= 56) 22f else 16f)
        typeface = sheetTypeface(context, bold = true)
        gravity = Gravity.CENTER
        background = GradientDrawable().apply {
            cornerRadius = sizePx * AVATAR_CORNER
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
    typeface = sheetTypeface(context, bold = true)
    background = GradientDrawable().apply {
        setColor(colors.primary)
        cornerRadius = dp(context, 24).toFloat()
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
    typeface = sheetTypeface(context, bold = true)
    isAllCaps = false
    setTextColor(colors.primary)
    setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
    background = GradientDrawable().apply {
        setColor(Color.TRANSPARENT)
        setStroke(dp(context, 1), colors.outline)
        cornerRadius = dp(context, 24).toFloat()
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

/** A quieter choice than the filled button's, told apart by its [icon]. */
internal fun tonalButton(
    context: Context,
    colors: SheetColors,
    label: String,
    @DrawableRes icon: Int,
    onClick: () -> Unit,
): Button = Button(context).apply {
    typeface = sheetTypeface(context, bold = true)
    isAllCaps = false
    setTextColor(colors.onSecondaryContainer)
    setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
    background = GradientDrawable().apply {
        setColor(colors.secondaryContainer)
        cornerRadius = dp(context, 24).toFloat()
    }
    // Flat, as Material's tonal button is.
    stateListAnimator = null
    minimumHeight = dp(context, 48)
    val size = dp(context, 18)
    val glyph = context.getDrawable(icon)?.mutate()?.apply {
        setTint(colors.onSecondaryContainer)
        setBounds(0, 0, size, size)
    }
    val centred = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) ImageSpan.ALIGN_CENTER else ImageSpan.ALIGN_BASELINE
    // In the text, not at the edge of the button: the two are centred together.
    text = SpannableStringBuilder("  $label").apply {
        if (glyph != null) setSpan(ImageSpan(glyph, centred), 0, 1, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
    }
    contentDescription = label
    setPadding(dp(context, 12), dp(context, 10), dp(context, 12), dp(context, 10))
    setOnClickListener { onClick() }
}

/** [buttons] side by side, sharing the width of the sheet. */
internal fun buttonRow(context: Context, buttons: List<Button>): LinearLayout = LinearLayout(context).apply {
    orientation = LinearLayout.HORIZONTAL
    setPadding(0, dp(context, 8), 0, 0)
    buttons.forEachIndexed { index, button ->
        addView(
            button,
            LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
                .apply { if (index > 0) marginStart = dp(context, 8) },
        )
    }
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
    typeface = sheetTypeface(context, bold = true)
    setBackgroundColor(Color.TRANSPARENT)
    minimumHeight = dp(context, 40)
    minWidth = dp(context, 64)
    // The platform's own least width would centre a short word in a wider button.
    minimumWidth = dp(context, 64)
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
    typeface = sheetTypeface(context, bold = true)
    isAllCaps = false
    setTextColor(if (selected) colors.onPrimaryContainer else colors.onSurfaceVariant)
    setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
    background = GradientDrawable().apply {
        setColor(if (selected) colors.primaryContainer else Color.TRANSPARENT)
        if (!selected) setStroke(dp(context, 1), colors.outline)
        cornerRadius = dp(context, 12).toFloat()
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
    val labelView = sheetText(context).apply {
        text = label
        setTextColor(colors.onSurfaceVariant)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
        typeface = sheetTypeface(context, bold = true)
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
        // No sheet input goes into the saved instance state, where it would
        // outlive the sheet in the activity's saved bundle: a secret never,
        // and a login name or site names the account it belongs to.
        isSaveEnabled = false
        applySheetInputConfiguration(isPassword, passwordVisible = false, submitsOnDone = onDone != null)
        // A password's input type sets a monospace face, which its reveal keeps.
        if (!isPassword) typeface = sheetTypeface(context)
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
    val err = sheetText(context).apply {
        setTextColor(colors.error)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
        visibility = View.GONE
        setPadding(0, dp(context, 4), 0, 0)
    }
    wrap.addView(err)
    return InputFieldHandle(wrap, edit, err)
}

/**
 * One item of a list. The [suggested] one stands on the accent colour and
 * says what a tap does; the others lie on the sheet itself.
 */
internal fun buildListRowView(
    context: Context,
    colors: SheetColors,
    title: String,
    subtitle: String?,
    leading: View?,
    badgeText: String? = null,
    suggested: Boolean = false,
    onClick: () -> Unit,
): View {
    val row = LinearLayout(context).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        background = GradientDrawable().apply {
            setColor(if (suggested) colors.primaryContainer else Color.TRANSPARENT)
            cornerRadius = dp(context, 22).toFloat()
        }
        minimumHeight = dp(context, if (suggested) 68 else 58)
        setPadding(dp(context, 12), dp(context, 8), dp(context, 16), dp(context, 8))
        layoutParams = LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.WRAP_CONTENT,
        ).apply {
            bottomMargin = dp(context, if (suggested) 6 else 0)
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
        sheetText(context).apply {
            text = title
            setTextColor(if (suggested) colors.onPrimaryContainer else colors.onSurface)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
            typeface = sheetTypeface(context, bold = true)
            maxLines = 1
        },
    )
    if (!subtitle.isNullOrBlank()) {
        textCol.addView(
            sheetText(context).apply {
                text = subtitle
                setTextColor(if (suggested) colors.onPrimaryContainer else colors.onSurfaceVariant)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                maxLines = 1
            },
        )
    }
    row.addView(textCol)
    if (suggested) {
        row.addView(
            sheetText(context).apply {
                text = "Fill"
                setTextColor(colors.onPrimaryContainer)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
                typeface = sheetTypeface(context, bold = true)
                setPadding(dp(context, 8), 0, 0, 0)
            },
        )
    }
    if (!badgeText.isNullOrBlank()) {
        row.addView(
            sheetText(context).apply {
                text = badgeText
                setTextColor(colors.error)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                typeface = sheetTypeface(context, bold = true)
                setPadding(dp(context, 8), 0, 0, 0)
            },
        )
    }
    return row
}

/** What "Always allow" means, said before the user chooses it for [packageName]. */
internal fun alwaysAllowNote(packageName: String): String =
    "Always allow lets $packageName have this login from now on, on every device and for anyone " +
        "you share it with. Another app that copies the name is still refused. " +
        "To undo it, edit the login and remove the app."

/** Why a browser gets no "Always allow". */
internal const val BROWSER_NOT_ALLOWED_NOTE =
    "This app is a browser and can show any website, so it cannot be always allowed."

/** Added to [BROWSER_NOT_ALLOWED_NOTE] for a browser Dern does not take the site from. */
internal const val TRUST_BROWSER_HINT =
    "If you trust it with every login, add it in Dern's settings, under Autofill, as a trusted browser: " +
        "Dern then fills by the site it shows."

/**
 * The buttons that settle a login that does not fit the app: [onOnce] fills
 * it this time, and [onAlways] also adds the app to the login's accepted
 * apps, when it is not null. That runs once at a time: it is handed a
 * function to call when it failed, which lets the user choose again.
 * [backFirst] makes going back the prominent choice.
 */
internal fun addAllowButtons(
    container: LinearLayout,
    colors: SheetColors,
    backLabel: String,
    onceLabel: String,
    onOnce: () -> Unit,
    onAlways: ((failed: () -> Unit) -> Unit)?,
    onBack: () -> Unit,
    backFirst: Boolean = false,
) {
    val context = container.context
    var busy = false
    val buttons = mutableListOf<Button>()
    fun add(label: String, onClick: () -> Unit): Button {
        val guarded = { if (!busy) onClick() }
        val button = if (buttons.isEmpty()) {
            primaryButton(context, colors, label, onClick = guarded)
        } else {
            outlinedButton(context, colors, label, onClick = guarded)
        }
        buttons += button
        container.addView(button)
        return button
    }

    if (backFirst) add(backLabel, onBack)
    add(if (onAlways == null) onceLabel else ALLOW_ONCE, onOnce)
    if (onAlways != null) {
        lateinit var always: Button
        fun setBusy(saving: Boolean) {
            busy = saving
            buttons.forEach { it.isEnabled = !saving }
            always.text = if (saving) "Saving…" else ALWAYS_ALLOW
        }
        always = add(ALWAYS_ALLOW) {
            setBusy(true)
            onAlways { setBusy(false) }
        }
    }
    if (!backFirst) add(backLabel, onBack)
}

internal const val ALLOW_ONCE = "Allow once"
internal const val ALWAYS_ALLOW = "Always allow this app"

/**
 * Asks before a secret field of [itemName] goes to [target], a site or app the
 * item is not saved for. Mirrors the login chooser's mismatch confirmation.
 * [onAlways] is there when [target] is an app the login can always allow.
 */
internal fun renderSecretMismatchConfirm(
    scaffold: SheetScaffold,
    itemName: String,
    fieldLabel: String,
    target: String,
    onFill: () -> Unit,
    onBack: () -> Unit,
    confirmLabel: String = "Fill anyway",
    note: String? = null,
    onAlways: ((failed: () -> Unit) -> Unit)? = null,
) {
    val activity = scaffold.activity
    val colors = scaffold.colors
    scaffold.setError(null)
    scaffold.showContent { container ->
        container.addView(titleText(activity, colors, "Fill secret on another site or app?", errorColor = true))
        val box = infoCard(activity, colors, isError = true)
        box.addView(
            sheetText(activity).apply {
                text = "\"$itemName\" is not saved for $target.\n\n" +
                    "Giving its $fieldLabel to the wrong site or app can expose it." +
                    note?.let { "\n\n$it" }.orEmpty()
                setTextColor(colors.onErrorContainer)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            },
        )
        container.addView(box)
        addAllowButtons(
            container = container,
            colors = colors,
            backLabel = "Back",
            onceLabel = confirmLabel,
            onOnce = onFill,
            onAlways = onAlways,
            onBack = onBack,
            backFirst = true,
        )
    }
}

/**
 * What the unlock sheet asks of the vault. The UniFFI build adapts a
 * `DernClient` to it; tests drive the sheet with a fake.
 */
internal interface SheetUnlocker {
    /** Whether the vault unlocks with the Keystore device key rather than a passphrase. */
    val usesDeviceKey: Boolean

    /** Unwraps the device key (behind biometrics) and unlocks with it. */
    suspend fun unlockWithDeviceKey()

    /** Unlocks with [passphrase]. */
    suspend fun unlockWithPassphrase(passphrase: String)

    /** Runs once the vault is unlocked, before the sheet's own continuation. */
    fun onUnlocked()

    /** The message the sheet shows for a failed unlock. */
    fun describe(error: Exception): String
}

internal fun renderUnlockSheet(
    scaffold: SheetScaffold,
    unlocker: SheetUnlocker,
    scope: CoroutineScope,
    reason: String?,
    promptAutomatically: Boolean = true,
    onUnlocked: () -> Unit,
) {
    val activity = scaffold.activity
    val colors = scaffold.colors
    var busy = false

    scaffold.setError(null)
    scaffold.showContent { container ->
        container.addView(titleText(activity, colors, "Unlock Dern"))
        if (!reason.isNullOrEmpty()) {
            container.addView(subtitleText(activity, colors, reason))
        }

        if (unlocker.usesDeviceKey) {
            val errorLabel = sheetText(activity).apply {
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
                        unlocker.unlockWithDeviceKey()
                        unlocker.onUnlocked()
                        onUnlocked()
                    } catch (e: CancellationException) {
                        throw e
                    } catch (e: Exception) {
                        errorLabel.text = unlocker.describe(e)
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
                        unlocker.unlockWithPassphrase(pass)
                        passphraseInput.editText.setText("")
                        unlocker.onUnlocked()
                        onUnlocked()
                    } catch (e: CancellationException) {
                        throw e
                    } catch (e: Exception) {
                        passphraseInput.setError(unlocker.describe(e))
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
