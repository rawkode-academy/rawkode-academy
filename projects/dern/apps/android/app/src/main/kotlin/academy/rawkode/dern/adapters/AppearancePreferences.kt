package academy.rawkode.dern.adapters

import academy.rawkode.dern.data.StoredAppearance
import academy.rawkode.dern.ui.theme.DernAppearance
import academy.rawkode.dern.ui.theme.DernSize
import academy.rawkode.dern.ui.theme.DernThemeMode
import academy.rawkode.dern.ui.theme.ThemePresetId

/** The theme for a stored appearance; an unknown or missing value falls back to the default. */
fun StoredAppearance.toDernAppearance(): DernAppearance = DernAppearance(
    preset = ThemePresetId.fromWire(themePreset) ?: ThemePresetId.Default,
    mode = DernThemeMode.fromWire(themeMode) ?: DernThemeMode.System,
    darkFlavorId = darkFlavor,
    size = DernSize.fromWire(size) ?: DernSize.Default,
)

/** What the appearance screen stores for [this], in the wire names the preferences keep. */
fun DernAppearance.toStoredAppearance(): StoredAppearance = StoredAppearance(
    themePreset = preset.wireName,
    darkFlavor = darkFlavorId,
    themeMode = mode.wireName,
    size = size.wireName,
)
