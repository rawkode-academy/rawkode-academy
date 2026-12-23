package academy.rawkode.dern.ui.theme

import androidx.compose.material3.ColorScheme

/**
 * Every theme preset. [wireName] is the value stored under `themePreset` in
 * `dern_appearance_prefs`, the same as the Flutter app's, so an upgrade keeps
 * the user's choice.
 */
enum class ThemePresetId(val wireName: String, val label: String, val subtitle: String) {
    MaterialYou("materialYou", "Material You", "Dynamic wallpaper palette on Android 12+"),
    Everforest("everforest", "Everforest", "Comfortable forest greens and warm earth tones"),
    Gruvbox("gruvbox", "Gruvbox", "Retro groove warm contrast"),
    Dracula("dracula", "Dracula", "Vibrant purple and cyan high-contrast theme"),
    Solarized("solarized", "Solarized", "Precision low-glare daylight & midnight colours"),
    Dern("dern", "Dern", "Restrained emerald and slate"),
    Catppuccin("catppuccin", "Catppuccin", "Soothing pastel palette (Latte & Mocha/Macchiato/Frappé)"),
    RosePine("rosePine", "Rosé Pine", "All natural pine, faux fur and a bit of soho vibes"),
    Nord("nord", "Nord", "Arctic, north-bluish colour palette"),
    TokyoNight("tokyoNight", "Tokyo Night", "Clean Tokyo dusk lights (Day, Night, Storm)"),
    ;

    companion object {
        /** The default on Android, as in the Flutter app. */
        val Default: ThemePresetId = MaterialYou

        /** Parses a stored wire name; null when unknown. */
        fun fromWire(raw: String?): ThemePresetId? =
            if (raw == null) null else entries.firstOrNull { it.wireName == raw }
    }
}

/** Light, dark or follow the system. [wireName] is the stored `themeMode` value. */
enum class DernThemeMode(val wireName: String) {
    System("system"),
    Light("light"),
    Dark("dark"),
    ;

    companion object {
        /** Parses a stored wire name; null when unknown. */
        fun fromWire(raw: String?): DernThemeMode? = entries.firstOrNull { it.wireName == raw }
    }
}

/** A Material colour scheme and the matching semantic colours. */
data class DernPalette(val scheme: ColorScheme, val semantic: DernSemanticColors)

/** One dark variant of a preset (Catppuccin Mocha, Rosé Pine Moon, …). [id] is the stored `darkFlavor`. */
data class ThemeFlavor(val id: String, val label: String, val palette: DernPalette)

/** A preset: one light palette and at least one dark flavour, the first being the default. */
data class ThemePresetDefinition(
    val id: ThemePresetId,
    val light: DernPalette,
    val darkFlavors: List<ThemeFlavor>,
    val lightFlavorLabel: String? = null,
) {
    init {
        require(darkFlavors.isNotEmpty()) { "a preset needs a dark flavour" }
    }

    /** The flavour stored as [flavorId], or the default when it is unknown. */
    fun darkFlavor(flavorId: String?): ThemeFlavor =
        darkFlavors.firstOrNull { it.id == flavorId } ?: darkFlavors.first()

    /** The palette for the given brightness and stored flavour. */
    fun palette(dark: Boolean, flavorId: String? = null): DernPalette =
        if (dark) darkFlavor(flavorId).palette else light
}

/**
 * What the user chose on the appearance screen. Persisting it is the app's
 * job (`dern_appearance_prefs`); the theme only reads it.
 */
data class DernAppearance(
    val preset: ThemePresetId = ThemePresetId.Default,
    val mode: DernThemeMode = DernThemeMode.System,
    val darkFlavorId: String? = null,
    val size: DernSize = DernSize.Default,
)
