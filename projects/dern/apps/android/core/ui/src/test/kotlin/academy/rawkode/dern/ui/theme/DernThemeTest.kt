package academy.rawkode.dern.ui.theme

import android.content.Context
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class DernThemeTest {
    @get:Rule
    val compose = createComposeRule()

    private val context: Context = ApplicationProvider.getApplicationContext()

    @Test
    fun everyPresetFromTheFlutterAppIsPortedWithItsStoredNames() {
        assertEquals(ThemePresetId.entries.toSet(), DernThemePresets.all.map { it.id }.toSet())
        val wireNames = listOf(
            "materialYou", "dern", "catppuccin", "rosePine", "nord",
            "tokyoNight", "gruvbox", "dracula", "solarized", "everforest",
        )
        assertEquals(wireNames, ThemePresetId.entries.map { it.wireName })
        for (preset in ThemePresetId.entries) {
            assertEquals(preset, ThemePresetId.fromWire(preset.wireName))
        }
        assertNull(ThemePresetId.fromWire("solarised"))
        assertEquals(ThemePresetId.MaterialYou, ThemePresetId.Default)
    }

    @Test
    fun darkFlavoursKeepTheirStoredIdsAndFallBackToTheFirst() {
        val catppuccin = DernThemePresets.byId(ThemePresetId.Catppuccin)
        assertEquals(listOf("mocha", "macchiato", "frappe"), catppuccin.darkFlavors.map { it.id })
        assertEquals("Latte", catppuccin.lightFlavorLabel)
        assertEquals(catppuccin.darkFlavors[1].palette, catppuccin.palette(dark = true, flavorId = "macchiato"))
        assertEquals(catppuccin.darkFlavors[0].palette, catppuccin.palette(dark = true, flavorId = "unknown"))
        assertEquals(catppuccin.light, catppuccin.palette(dark = false, flavorId = "macchiato"))

        assertEquals(listOf("main", "moon"), DernThemePresets.byId(ThemePresetId.RosePine).darkFlavors.map { it.id })
        assertEquals(listOf("night", "storm"), DernThemePresets.byId(ThemePresetId.TokyoNight).darkFlavors.map { it.id })
    }

    @Test
    fun theDernPaletteKeepsTheFlutterAnchorsAndDerivations() {
        val dern = DernThemePresets.byId(ThemePresetId.Dern)
        val light = dern.light.scheme
        assertEquals(Color(0xFF006B56), light.primary)
        assertEquals(Color(0xFFF6FAF8), light.surface)
        // A dark primary takes white ink, as Flutter's _inkOver chose.
        assertEquals(Color.White, light.onPrimary)
        val dark = dern.palette(dark = true).scheme
        assertEquals(Color(0xFF7DD3B8), dark.primary)
        // A light primary in the dark scheme takes the darkest surface as ink.
        assertEquals(Color(0xFF0B0E10), dark.onPrimary)
        assertEquals(Color(0xFF15803D), dern.light.semantic.success)
        assertTrue(dern.light.semantic.successContainer.luminance() > dern.light.semantic.success.luminance())
    }

    @Test
    fun storedThemeModesParse() {
        assertEquals(DernThemeMode.Dark, DernThemeMode.fromWire("dark"))
        assertEquals(DernThemeMode.System, DernThemeMode.fromWire("system"))
        assertNull(DernThemeMode.fromWire(null))
    }

    @Test
    fun materialYouFallsBackToTheDernPaletteBeforeAndroid12() {
        val palette = resolvePalette(
            context,
            DernAppearance(preset = ThemePresetId.MaterialYou),
            dark = false,
            dynamicColorAvailable = false,
        )
        assertEquals(DernThemePresets.byId(ThemePresetId.Dern).light, palette)
    }

    @Test
    fun materialYouUsesTheDynamicSchemeOnAndroid12AndLater() {
        val palette = resolvePalette(context, DernAppearance(preset = ThemePresetId.MaterialYou), dark = false)
        assertNotEquals(DernThemePresets.byId(ThemePresetId.Dern).light.scheme, palette.scheme)
    }

    @Test
    fun compactDrawsSmallerRowsAndText() {
        val drawn = mutableMapOf<DernSize, Pair<DernMetrics, Float>>()
        compose.setContent {
            for (size in DernSize.entries) {
                DernTheme(DernAppearance(size = size)) {
                    drawn[size] = LocalDernMetrics.current to MaterialTheme.typography.bodyLarge.fontSize.value
                }
            }
        }
        compose.waitForIdle()

        val (standard, standardText) = drawn.getValue(DernSize.Default)
        val (compact, compactText) = drawn.getValue(DernSize.Compact)
        assertTrue(compact.tile < standard.tile && compact.rowPadding < standard.rowPadding)
        assertTrue(compactText < standardText)
        assertTrue("a row is still a full touch target", compact.row >= 48.dp)
    }

    @Test
    fun theThemeAppliesThePresetToMaterial() {
        var primary = Color.Unspecified
        compose.setContent {
            DernTheme(DernAppearance(preset = ThemePresetId.Nord, mode = DernThemeMode.Dark)) {
                primary = MaterialTheme.colorScheme.primary
                Text("Nord")
            }
        }
        compose.onNodeWithText("Nord").assertExists()
        assertEquals(Color(0xFF88C0D0), primary)
    }
}
