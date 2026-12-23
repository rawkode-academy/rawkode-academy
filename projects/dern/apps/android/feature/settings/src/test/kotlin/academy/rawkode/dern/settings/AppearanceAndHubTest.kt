package academy.rawkode.dern.settings

import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.ui.theme.DernSize
import academy.rawkode.dern.ui.theme.DernThemeMode
import academy.rawkode.dern.ui.theme.DernThemePresets
import academy.rawkode.dern.ui.theme.ThemePresetId
import android.os.Looper
import androidx.activity.ComponentActivity
import androidx.compose.material3.Text
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** The appearance choices and the website icons opt-in, and the hub's two layouts. */
@RunWith(AndroidJUnit4::class)
class AppearanceAndHubTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val dependencies = FakeSettingsDependencies()

    private fun appearanceViewModel(): AppearanceViewModel {
        val owner = object : ViewModelStoreOwner {
            override val viewModelStore = ViewModelStore()
        }
        return ViewModelProvider.create(owner, AppearanceViewModel.factory(dependencies))[AppearanceViewModel::class]
            .also { shadowOf(Looper.getMainLooper()).idle() }
    }

    @Test
    fun websiteIconsAreOffByDefaultAndTheSwitchDisclosesGoogle() {
        compose.setContent { AppearanceScreen(dependencies) }
        compose.waitForIdle()

        compose.onNodeWithTag(AppearanceTags.WEBSITE_ICONS).performScrollTo().assertIsOff()
        compose.onNodeWithText(WEBSITE_ICONS_DISCLOSURE).assertExists()
        assert(WEBSITE_ICONS_DISCLOSURE.contains("Google") && WEBSITE_ICONS_DISCLOSURE.contains("IP address"))

        compose.onNodeWithTag(AppearanceTags.WEBSITE_ICONS).performClick()
        compose.waitForIdle()

        compose.onNodeWithTag(AppearanceTags.WEBSITE_ICONS).assertIsOn()
        assertEquals("the opt-in goes to Rust", listOf(true), dependencies.appearance.iconChanges)
    }

    @Test
    fun aPresetStartsAtItsDefaultDarkFlavourAndChoicesAreStored() {
        val viewModel = appearanceViewModel()
        val preset = ThemePresetId.entries.first { it != ThemePresetId.MaterialYou && DernThemePresets.byId(it).darkFlavors.size > 1 }
        viewModel.setPreset(preset)
        viewModel.setDarkFlavor(DernThemePresets.byId(preset).darkFlavors.last().id)
        viewModel.setMode(DernThemeMode.Dark)

        val stored = dependencies.appearance.appearance.value
        assertEquals(preset, stored.preset)
        assertEquals(DernThemeMode.Dark, stored.mode)
        assertEquals(DernThemePresets.byId(preset).darkFlavors.last().id, stored.darkFlavorId)

        val other = ThemePresetId.entries.first { it != preset }
        viewModel.setPreset(other)
        assertNull("a new preset drops the old flavour", dependencies.appearance.appearance.value.darkFlavorId)
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp")
    fun aSizeAndColoursAreChosenOnTheScreen() {
        compose.setContent { AppearanceScreen(dependencies) }
        compose.waitForIdle()

        compose.onNodeWithText("Compact").performClick()
        compose.onNodeWithText("Nord").performScrollTo().performClick()
        compose.waitForIdle()

        val stored = dependencies.appearance.appearance.value
        assertEquals(DernSize.Compact, stored.size)
        assertEquals(ThemePresetId.Nord, stored.preset)
        compose.onNodeWithText("Compact").assertIsSelected()
        compose.onNodeWithText("Nord").assertIsSelected()
    }

    @Test
    fun aLockForgetsTheIconsAnswer() {
        val viewModel = appearanceViewModel()
        assertEquals(false, viewModel.state.value.websiteIcons)

        dependencies.lock.lock()
        shadowOf(Looper.getMainLooper()).idle()

        assertNull(viewModel.state.value.websiteIcons)
    }

    @Test
    fun onAPhoneTheHubShowsWhatIsSetAndOpensEachPaneAsAScreen() {
        val opened = mutableListOf<DernRoute>()
        compose.setContent {
            SettingsHubScreen(dependencies, onOpen = { opened += it }, paneContent = { Text("pane $it") })
        }
        compose.waitForIdle()

        compose.onNodeWithText("3").assertExists()
        compose.onNodeWithText("2 waiting").assertExists()
        compose.onNodeWithText("5 minutes").assertExists()
        compose.onNodeWithText("Off").assertExists()
        compose.onNodeWithTag(SettingsHubTags.DETAIL).assertDoesNotExist()
        compose.onNodeWithText(SettingsPane.Account.title).performClick()

        assertEquals(listOf<DernRoute>(DernRoute.Account), opened)
    }

    @Test
    @Config(qualifiers = "w1000dp-h800dp")
    fun onAWideScreenTheHubShowsThePickedPaneBesideTheList() {
        val opened = mutableListOf<DernRoute>()
        compose.setContent {
            SettingsHubScreen(dependencies, onOpen = { opened += it }, paneContent = { Text("pane $it") })
        }
        compose.waitForIdle()

        compose.onNodeWithText("pane ${DernRoute.Appearance}").assertExists()
        compose.onNodeWithText(SettingsPane.DevicesSync.title).performClick()
        compose.waitForIdle()

        compose.onNodeWithText("pane ${DernRoute.DevicesSync}").assertExists()
        assertFalse("nothing is pushed on a wide screen", opened.isNotEmpty())
    }
}
