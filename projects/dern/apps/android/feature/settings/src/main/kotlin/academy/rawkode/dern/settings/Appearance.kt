package academy.rawkode.dern.settings

import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.ui.components.ChoiceRow
import academy.rawkode.dern.ui.components.DernGroup
import academy.rawkode.dern.ui.components.SectionHeader
import academy.rawkode.dern.ui.components.SwitchRow
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.icons.ItemIcon
import academy.rawkode.dern.ui.theme.DernAppearance
import academy.rawkode.dern.ui.theme.DernTheme
import academy.rawkode.dern.ui.theme.DernThemeMode
import academy.rawkode.dern.ui.theme.DernThemePresets
import academy.rawkode.dern.ui.theme.ThemePresetId
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import android.os.Build
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** What the website icons switch says under its title: what turning it on sends, and to whom. */
const val WEBSITE_ICONS_DISCLOSURE =
    "Off by default. When on, each item's website domain is sent to Google's favicon service, " +
        "which also sees this device's IP address."

/** The Appearance screen's state. [websiteIcons] is `null` until Rust answered. */
data class AppearanceUiState(
    val appearance: DernAppearance = DernAppearance(),
    val websiteIcons: Boolean? = null,
    val savingWebsiteIcons: Boolean = false,
    val message: String? = null,
)

/**
 * The appearance choices, stored as the Flutter build stored them, and the
 * website icons opt-in, which Rust seals in the keyring (off by default).
 */
class AppearanceViewModel(
    private val settings: AppearanceSettings,
    lock: LockController,
) : ViewModel() {
    private val mutableState = MutableStateFlow(AppearanceUiState(appearance = settings.appearance.value))

    /** What the screen shows. */
    val state: StateFlow<AppearanceUiState> = mutableState.asStateFlow()

    init {
        viewModelScope.launch {
            settings.appearance.collect { stored -> mutableState.update { it.copy(appearance = stored) } }
        }
        val epoch = lock.lockEpoch.value
        viewModelScope.launch {
            lock.lockEpoch.collect { if (it != epoch) mutableState.update { state -> state.copy(websiteIcons = null) } }
        }
        viewModelScope.launch {
            val enabled = attempt { settings.websiteIconsEnabled() }
            if (enabled != null) mutableState.update { it.copy(websiteIcons = enabled) }
        }
    }

    /** Follow the system, or always light or dark. */
    fun setMode(mode: DernThemeMode) = save(mutableState.value.appearance.copy(mode = mode))

    /** Picks a preset; its dark flavour starts at the preset's default. */
    fun setPreset(preset: ThemePresetId) {
        val current = mutableState.value.appearance
        if (current.preset == preset) return
        save(current.copy(preset = preset, darkFlavorId = null))
    }

    /** Picks the dark flavour of the current preset. */
    fun setDarkFlavor(flavorId: String) = save(mutableState.value.appearance.copy(darkFlavorId = flavorId))

    /** Turns website icons on or off in Rust. */
    fun setWebsiteIcons(enabled: Boolean) {
        if (mutableState.value.savingWebsiteIcons) return
        mutableState.update { it.copy(savingWebsiteIcons = true) }
        viewModelScope.launch {
            val done = attempt { settings.setWebsiteIconsEnabled(enabled) }
            mutableState.update {
                it.copy(
                    savingWebsiteIcons = false,
                    websiteIcons = if (done != null) enabled else it.websiteIcons,
                )
            }
        }
    }

    /** The message was shown. */
    fun messageShown() {
        mutableState.update { it.copy(message = null) }
    }

    private fun save(appearance: DernAppearance) {
        settings.save(appearance)
        mutableState.update { it.copy(appearance = appearance) }
    }

    private suspend fun <T> attempt(block: suspend () -> T): T? = try {
        block()
    } catch (e: CancellationException) {
        throw e
    } catch (e: DernFailure) {
        mutableState.update { it.copy(message = e.userMessage) }
        null
    }

    companion object {
        /** Builds the screen's ViewModel over [dependencies]. */
        fun factory(dependencies: SettingsDependencies): ViewModelProvider.Factory = viewModelFactory {
            initializer { AppearanceViewModel(dependencies.appearance, dependencies.lock) }
        }
    }
}

/** Test tags of the Appearance screen. */
object AppearanceTags {
    const val WEBSITE_ICONS = "appearance-website-icons"
    const val PREVIEW = "appearance-preview"
}

/** Colour mode, theme presets and their dark flavours, a live preview, and the website icons opt-in. */
@Composable
fun AppearanceScreen(dependencies: SettingsDependencies) {
    val viewModel: AppearanceViewModel = viewModel(factory = AppearanceViewModel.factory(dependencies))
    val state by viewModel.state.collectAsState()
    val snackbars = LocalSnackbarHostState.current
    LaunchedEffect(state.message) {
        val message = state.message ?: return@LaunchedEffect
        snackbars?.showSnackbar(message)
        viewModel.messageShown()
    }
    val appearance = state.appearance
    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(20.dp),
    ) {
        Section("Colour mode") {
            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                DernThemeMode.entries.forEachIndexed { index, mode ->
                    SegmentedButton(
                        selected = appearance.mode == mode,
                        onClick = { viewModel.setMode(mode) },
                        shape = SegmentedButtonDefaults.itemShape(index, DernThemeMode.entries.size),
                        label = { Text(mode.label) },
                    )
                }
            }
        }

        Section("Theme") {
            DernGroup {
                for (preset in ThemePresetId.entries) {
                    val subtitle = if (preset == ThemePresetId.MaterialYou && Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
                        "Needs Android 12 or later: uses the Dern palette here"
                    } else {
                        preset.subtitle
                    }
                    ChoiceRow(
                        title = preset.label,
                        subtitle = subtitle,
                        selected = appearance.preset == preset,
                        onSelect = { viewModel.setPreset(preset) },
                        trailing = { PresetSwatch(DernAppearance(mode = appearance.mode, preset = preset)) },
                    )
                }
            }
        }

        val flavors = DernThemePresets.byId(appearance.preset).darkFlavors
        if (appearance.preset != ThemePresetId.MaterialYou && flavors.size > 1) {
            val current = DernThemePresets.byId(appearance.preset).darkFlavor(appearance.darkFlavorId)
            Section("${appearance.preset.label} dark flavour") {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    for (flavor in flavors) {
                        FilterChip(
                            selected = flavor.id == current.id,
                            onClick = { viewModel.setDarkFlavor(flavor.id) },
                            label = { Text(flavor.label) },
                        )
                    }
                }
            }
        }

        Section("Icons") {
            val enabled = state.websiteIcons
            DernGroup {
                SwitchRow(
                    title = "Website icons",
                    subtitle = WEBSITE_ICONS_DISCLOSURE,
                    checked = enabled == true,
                    enabled = enabled != null && !state.savingWebsiteIcons,
                    onCheckedChange = viewModel::setWebsiteIcons,
                    icon = DernIcons.Web,
                    modifier = Modifier.testTag(AppearanceTags.WEBSITE_ICONS),
                )
            }
        }

        Section("Preview") {
            LivePreview(appearance)
        }
    }
}

/** The main colours of [appearance], in its own theme. */
@Composable
private fun PresetSwatch(appearance: DernAppearance) {
    DernTheme(appearance) {
        val scheme = MaterialTheme.colorScheme
        Row(horizontalArrangement = Arrangement.spacedBy((-6).dp)) {
            for (color in listOf(scheme.primary, scheme.secondaryContainer, scheme.tertiary)) {
                Box(Modifier.size(20.dp).clip(CircleShape).background(color))
            }
        }
    }
}

/** A sample of the chosen theme, drawn in it whatever the app is drawn in. */
@Composable
private fun LivePreview(appearance: DernAppearance) {
    DernTheme(appearance) {
        Card(Modifier.fillMaxWidth().testTag(AppearanceTags.PREVIEW)) {
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    ItemIcon("Example login")
                    Column {
                        Text("Example login", style = MaterialTheme.typography.titleMedium)
                        Text("someone@example.com", style = MaterialTheme.typography.bodyMedium)
                    }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Button(onClick = {}) { Text("Open") }
                    AssistChip(onClick = {}, label = { Text("Strong") })
                }
            }
        }
    }
}

@Composable
internal fun Section(title: String, content: @Composable () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        SectionHeader(title)
        content()
    }
}

private val DernThemeMode.label: String
    get() = when (this) {
        DernThemeMode.System -> "System"
        DernThemeMode.Light -> "Light"
        DernThemeMode.Dark -> "Dark"
    }
