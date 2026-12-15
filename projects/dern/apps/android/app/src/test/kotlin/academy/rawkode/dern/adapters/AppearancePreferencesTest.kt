package academy.rawkode.dern.adapters

import academy.rawkode.dern.data.StoredAppearance
import academy.rawkode.dern.ui.theme.DernAppearance
import academy.rawkode.dern.ui.theme.DernThemeMode
import academy.rawkode.dern.ui.theme.ThemePresetId
import org.junit.Assert.assertEquals
import org.junit.Test

/** The stored appearance and the theme agree on the Flutter build's wire names. */
class AppearancePreferencesTest {
    @Test
    fun theFlutterWireNamesPickTheirPresetModeAndFlavour() {
        assertEquals(
            DernAppearance(ThemePresetId.Catppuccin, DernThemeMode.Dark, "frappe"),
            StoredAppearance("catppuccin", "frappe", "dark").toDernAppearance(),
        )
    }

    @Test
    fun unknownOrMissingValuesFallBackToTheDefaults() {
        assertEquals(DernAppearance(), StoredAppearance().toDernAppearance())
        assertEquals(DernAppearance(), StoredAppearance("vaporwave", null, "sepia").toDernAppearance())
    }

    @Test
    fun everyAppearanceRoundTrips() {
        for (preset in ThemePresetId.entries) {
            for (mode in DernThemeMode.entries) {
                val appearance = DernAppearance(preset, mode, "moon")
                assertEquals(appearance, appearance.toStoredAppearance().toDernAppearance())
            }
        }
    }
}
