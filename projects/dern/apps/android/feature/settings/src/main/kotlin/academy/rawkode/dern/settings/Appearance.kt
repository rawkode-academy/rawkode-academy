package academy.rawkode.dern.settings

import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.ui.components.DernChip
import academy.rawkode.dern.ui.components.DernGroup
import academy.rawkode.dern.ui.components.DernRow
import academy.rawkode.dern.ui.components.SectionHeader
import academy.rawkode.dern.ui.components.SegmentedChoice
import academy.rawkode.dern.ui.components.SwitchRow
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.icons.ItemIcon
import academy.rawkode.dern.ui.theme.DernAppearance
import academy.rawkode.dern.ui.theme.DernRadius
import academy.rawkode.dern.ui.theme.DernSize
import academy.rawkode.dern.ui.theme.DernTheme
import academy.rawkode.dern.ui.theme.DernThemeMode
import academy.rawkode.dern.ui.theme.DernThemePresets
import academy.rawkode.dern.ui.theme.ThemePresetId
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import android.os.Build
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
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

    /** Picks how big rows and titles are drawn. */
    fun setSize(size: DernSize) = save(mutableState.value.appearance.copy(size = size))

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

/** A live preview, the size, the colours, the brightness, and the website icons opt-in. */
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
            .padding(top = 6.dp, bottom = 24.dp),
        verticalArrangement = Arrangement.spacedBy(22.dp),
    ) {
        LivePreview(appearance)

        Block("Size", "Text also follows your phone’s font and display size.") {
            SegmentedChoice(
                options = DernSize.entries,
                selected = appearance.size,
                onSelect = viewModel::setSize,
                label = { it.label },
                modifier = Modifier.padding(horizontal = 12.dp),
            )
        }

        Block("Colours", appearance.preset.explanation()) {
            Row(
                modifier = Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 14.dp).selectableGroup(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                for (preset in ThemePresetId.entries) {
                    PresetSwatch(
                        appearance = DernAppearance(
                            mode = appearance.mode,
                            preset = preset,
                            darkFlavorId = appearance.darkFlavorId.takeIf { preset == appearance.preset },
                        ),
                        selected = appearance.preset == preset,
                        onSelect = { viewModel.setPreset(preset) },
                    )
                }
            }
            val flavors = DernThemePresets.byId(appearance.preset).darkFlavors
            if (appearance.preset != ThemePresetId.MaterialYou && flavors.size > 1) {
                val current = DernThemePresets.byId(appearance.preset).darkFlavor(appearance.darkFlavorId)
                FlowRow(
                    modifier = Modifier.padding(horizontal = 16.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    for (flavor in flavors) {
                        DernChip(
                            label = flavor.label,
                            selected = flavor.id == current.id,
                            onClick = { viewModel.setDarkFlavor(flavor.id) },
                        )
                    }
                }
            }
        }

        Block("Brightness") {
            SegmentedChoice(
                options = DernThemeMode.entries,
                selected = appearance.mode,
                onSelect = viewModel::setMode,
                label = { it.label },
                modifier = Modifier.padding(horizontal = 12.dp),
            )
        }

        val icons = state.websiteIcons
        DernGroup(Modifier.padding(horizontal = 12.dp), title = "Item icons") {
            SwitchRow(
                title = "Website icons",
                subtitle = WEBSITE_ICONS_DISCLOSURE,
                checked = icons == true,
                enabled = icons != null && !state.savingWebsiteIcons,
                onCheckedChange = viewModel::setWebsiteIcons,
                modifier = Modifier.testTag(AppearanceTags.WEBSITE_ICONS),
            )
        }
    }
}

/** A titled part of the screen, with an optional [note] under it. */
@Composable
private fun Block(title: String, note: String? = null, content: @Composable () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        SectionHeader(title, Modifier.padding(horizontal = 12.dp))
        content()
        if (note != null) {
            Text(
                note,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 16.dp),
            )
        }
    }
}

private fun ThemePresetId.explanation(): String = when {
    this != ThemePresetId.MaterialYou -> "$subtitle."
    Build.VERSION.SDK_INT < Build.VERSION_CODES.S -> "Material You needs Android 12 or later: Dern’s own colours are used here."
    else -> "Material You takes its colours from your wallpaper."
}

/** A small screen drawn in [appearance], to pick its colours by. */
@Composable
private fun PresetSwatch(appearance: DernAppearance, selected: Boolean, onSelect: () -> Unit) {
    val outline = if (selected) {
        BorderStroke(3.dp, MaterialTheme.colorScheme.primary)
    } else {
        BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant)
    }
    Column(
        modifier = Modifier
            .width(82.dp)
            .clip(RoundedCornerShape(topStart = 18.dp, topEnd = 18.dp, bottomStart = 10.dp, bottomEnd = 10.dp))
            .selectable(selected, role = Role.RadioButton, onClick = onSelect)
            // Room for the label inside the rounded corners.
            .padding(bottom = 10.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(7.dp),
    ) {
        DernTheme(appearance) {
            val scheme = MaterialTheme.colorScheme
            Column(
                modifier = Modifier
                    .size(width = 78.dp, height = 92.dp)
                    .clip(RoundedCornerShape(18.dp))
                    .background(scheme.surface)
                    .border(outline, RoundedCornerShape(18.dp))
                    .padding(9.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Box(Modifier.size(width = 42.dp, height = 8.dp).clip(CircleShape).background(scheme.onSurface))
                Box(
                    Modifier.weight(1f).fillMaxWidth().clip(RoundedCornerShape(9.dp))
                        .background(scheme.surfaceContainerHigh),
                )
                Row(horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                    Box(Modifier.weight(1f).height(16.dp).clip(CircleShape).background(scheme.primary))
                    Box(Modifier.size(16.dp).clip(RoundedCornerShape(6.dp)).background(scheme.tertiaryContainer))
                }
            }
        }
        Text(
            appearance.preset.label,
            style = MaterialTheme.typography.labelMedium,
            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
            textAlign = TextAlign.Center,
        )
    }
}

/** Two made-up items as the vault list shows them, drawn as chosen here. */
@Composable
private fun LivePreview(appearance: DernAppearance) {
    DernTheme(appearance) {
        val shape = RoundedCornerShape(DernRadius.Panel)
        Column(
            Modifier
                .padding(horizontal = 12.dp)
                .fillMaxWidth()
                .clip(shape)
                .background(MaterialTheme.colorScheme.surface)
                .border(1.dp, MaterialTheme.colorScheme.outlineVariant, shape)
                .padding(vertical = 6.dp)
                .testTag(AppearanceTags.PREVIEW),
        ) {
            DernRow(
                title = "Harbour Cloud",
                subtitle = "sam@example.com",
                plain = true,
                leading = { ItemIcon("Harbour Cloud") },
                trailing = { PreviewCopy() },
            )
            DernRow(
                title = "Everyday card",
                subtitle = "Ends 4417",
                plain = true,
                leading = { ItemIcon("Everyday card", kind = "#CreditCard") },
                trailing = { PreviewCopy() },
            )
        }
    }
}

/** The copy button of a row, as a picture: the preview has nothing to copy. */
@Composable
private fun PreviewCopy() {
    Icon(
        DernIcons.Copy,
        contentDescription = null,
        tint = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(end = 9.dp).size(22.dp),
    )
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
        DernThemeMode.System -> "Follow phone"
        DernThemeMode.Light -> "Light"
        DernThemeMode.Dark -> "Dark"
    }
