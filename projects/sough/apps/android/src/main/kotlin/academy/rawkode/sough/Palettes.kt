package academy.rawkode.sough

import androidx.compose.material3.*
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp

// Match theme_presets.dart identifiers and base colours for existing installations.
internal val palettes = mapOf(
    // Rawkode Academy brand: tokens from packages/design-system/panda.config.ts. Built in rawkodeScheme().
    "rawkode" to mapOf(
        "light" to colours(0xFFF4F7FB, 0xFF0C1626, 0xFFC2185B, 0xFF33425A, 0xFF6D28D9, 0xFFEAF0F8),
        "default" to colours(0xFF0A1220, 0xFFE8EEF8, 0xFFFF7AB6, 0xFFBFCBDD, 0xFFC4B5FD, 0xFF111D31),
    ),
    "sough" to mapOf(
        "light" to colours(0xFFF6FAFA, 0xFF161D1E, 0xFF0D6E6E, 0xFF4A6365, 0xFF6B5780, 0xFFE8F0F1),
        "default" to colours(0xFF0F1416, 0xFFDEE4E5, 0xFF7FD5D5, 0xFFA9C5C7, 0xFFCBB2E5, 0xFF1C2428),
    ),
    "catppuccin" to mapOf(
        "light" to colours(0xFFEFF1F5, 0xFF4C4F69, 0xFF8839EF, 0xFF179299, 0xFF1E66F5, 0xFFDCE0E8),
        "mocha" to colours(0xFF1E1E2E, 0xFFCDD6F4, 0xFFCBA6F7, 0xFF94E2D5, 0xFF89B4FA, 0xFF26273A),
        "macchiato" to colours(0xFF24273A, 0xFFCAD3F5, 0xFFC6A0F6, 0xFF8BD5CA, 0xFF8AADF4, 0xFF2D3145),
        "frappe" to colours(0xFF303446, 0xFFC6D0F5, 0xFFCA9EE6, 0xFF81C8BE, 0xFF8CAAEE, 0xFF393D52),
    ),
    "rosePine" to mapOf(
        "light" to colours(0xFFFAF4ED, 0xFF575279, 0xFF907AA9, 0xFF286983, 0xFFD7827E, 0xFFF2E9E1),
        "main" to colours(0xFF191724, 0xFFE0DEF4, 0xFFC4A7E7, 0xFF9CCFD8, 0xFFEBBCBA, 0xFF26233A),
        "moon" to colours(0xFF232136, 0xFFE0DEF4, 0xFFC4A7E7, 0xFF9CCFD8, 0xFFEA9A97, 0xFF322E49),
    ),
    "nord" to mapOf(
        "light" to colours(0xFFECEFF4, 0xFF2E3440, 0xFF4C6E99, 0xFF3E7878, 0xFF8F5D8A, 0xFFDDE3EC),
        "polarNight" to colours(0xFF2E3440, 0xFFECEFF4, 0xFF88C0D0, 0xFF81A1C1, 0xFFB48EAD, 0xFF434C5E),
    ),
    "tokyoNight" to mapOf(
        "light" to colours(0xFFE1E2E7, 0xFF343B58, 0xFF2E7DE9, 0xFF007197, 0xFF7847BD, 0xFFDCDDE3),
        "night" to colours(0xFF1A1B26, 0xFFC0CAF5, 0xFF7AA2F7, 0xFF7DCFFF, 0xFFBB9AF7, 0xFF202330),
        "storm" to colours(0xFF24283B, 0xFFC0CAF5, 0xFF7AA2F7, 0xFF7DCFFF, 0xFFBB9AF7, 0xFF292E42),
    ),
    "gruvbox" to mapOf(
        "light" to colours(0xFFFBF1C7, 0xFF3C3836, 0xFF076678, 0xFF427B58, 0xFFAF3A03, 0xFFEBDBB2),
        "dark" to colours(0xFF282828, 0xFFEBDBB2, 0xFF83A598, 0xFF8EC07C, 0xFFFABD2F, 0xFF3C3836),
    ),
    "dracula" to mapOf(
        "light" to colours(0xFFFFFBEB, 0xFF1F1F1F, 0xFF644AC9, 0xFF036A96, 0xFFA3144D, 0xFFEDE8D7),
        "dracula" to colours(0xFF282A36, 0xFFF8F8F2, 0xFFBD93F9, 0xFF8BE9FD, 0xFFFF79C6, 0xFF313341),
    ),
    "solarized" to mapOf(
        "light" to colours(0xFFFDF6E3, 0xFF073642, 0xFF2075B8, 0xFF1F877E, 0xFF5E62B5, 0xFFEEE8D5),
        "dark" to colours(0xFF002B36, 0xFFEEE8D5, 0xFF399CE0, 0xFF2AA198, 0xFF8388DB, 0xFF0B3E4B),
    ),
    "everforest" to mapOf(
        "light" to colours(0xFFFDF6E3, 0xFF5C6A72, 0xFF3A94C5, 0xFF8DA101, 0xFFDF69BA, 0xFFEFebd4),
        "medium" to colours(0xFF2D353B, 0xFFD3C6AA, 0xFFA7C080, 0xFF83C092, 0xFF7FBBB3, 0xFF3D484D),
    ),
)
private fun colours(vararg values: Long) = values.map { Color(it) }

private fun rawkodeScheme(dark: Boolean): ColorScheme {
    fun c(light: Long, night: Long) = Color(if (dark) night else light)
    val canvas = c(0xFFF4F7FB, 0xFF0A1220); val ground = c(0xFFEAF0F8, 0xFF0D1728); val panel = c(0xFFFFFFFF, 0xFF111D31)
    val border = c(0xFFCFDAE8, 0xFF22324D); val text = c(0xFF0C1626, 0xFFE8EEF8); val soft = c(0xFF33425A, 0xFFBFCBDD)
    val muted = c(0xFF526178, 0xFF8FA0B8); val accent = c(0xFFC2185B, 0xFFFF7AB6); val onAccent = c(0xFFFFFFFF, 0xFF2A0616)
    val sky = c(0xFF0369A1, 0xFF7DD3FC); val violet = c(0xFF6D28D9, 0xFFC4B5FD); val rust = c(0xFFB23B26, 0xFFEF8F78)
    val base = if (dark) darkColorScheme() else lightColorScheme()
    return base.copy(
        background = canvas, onBackground = text, surface = canvas, onSurface = text,
        surfaceVariant = ground, onSurfaceVariant = muted, surfaceTint = accent,
        primary = accent, onPrimary = onAccent,
        primaryContainer = lerp(canvas, accent, if (dark) 0.22f else 0.14f), onPrimaryContainer = text,
        secondary = sky, onSecondary = canvas,
        secondaryContainer = lerp(canvas, accent, if (dark) 0.22f else 0.14f), onSecondaryContainer = text,
        tertiary = violet, onTertiary = canvas, tertiaryContainer = lerp(canvas, violet, 0.2f), onTertiaryContainer = text,
        error = rust, onError = canvas,
        surfaceContainerLowest = canvas, surfaceContainerLow = canvas, surfaceContainer = ground,
        surfaceContainerHigh = panel, surfaceContainerHighest = lerp(panel, text, 0.06f),
        outline = c(0xFF6D7C93, 0xFF64768F), outlineVariant = border,
    )
}

internal fun palette(name: String, flavour: String, dark: Boolean): ColorScheme {
    if (name == "rawkode") return rawkodeScheme(dark)
    val options = palettes[name] ?: palettes.getValue("sough")
    val base = if (dark) darkColorScheme() else lightColorScheme()
    val scheme = if (!dark) options.getValue("light") else options[flavour.takeUnless { it == "light" }]
        ?: options.values.elementAt(1)
    val bg = scheme[0]; val text = scheme[1]; val primary = scheme[2]
    val secondary = scheme[3]; val tertiary = scheme[4]; val container = scheme[5]
    return base.copy(
        background = bg, surface = bg, onBackground = text, onSurface = text,
        primary = primary, onPrimary = bg,
        primaryContainer = lerp(bg, primary, 0.24f), onPrimaryContainer = text,
        secondary = secondary, onSecondary = bg,
        secondaryContainer = lerp(bg, secondary, 0.2f), onSecondaryContainer = text,
        tertiary = tertiary, onTertiary = bg,
        tertiaryContainer = lerp(bg, tertiary, 0.2f), onTertiaryContainer = text,
        surfaceVariant = container, onSurfaceVariant = lerp(bg, text, 0.72f),
        surfaceContainerLowest = lerp(bg, container, 0.4f), surfaceContainerLow = lerp(bg, container, 0.7f),
        surfaceContainer = container, surfaceContainerHigh = lerp(container, text, 0.05f),
        surfaceContainerHighest = lerp(container, text, 0.1f),
        outline = lerp(bg, text, 0.45f), outlineVariant = lerp(bg, text, 0.16f),
    )
}
