package academy.rawkode.dern.adapters

import academy.rawkode.dern.data.AutofillSettingsIntents
import academy.rawkode.dern.data.InstalledApps
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.PreferencesStore
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.data.WebsiteIcons
import academy.rawkode.dern.settings.AccountSecuritySource
import academy.rawkode.dern.settings.AppearanceSettings
import academy.rawkode.dern.settings.SettingsDependencies
import academy.rawkode.dern.settings.SettingsHubSource
import academy.rawkode.dern.settings.TrustedAppsSource
import academy.rawkode.dern.ui.theme.DernAppearance
import kotlinx.coroutines.flow.StateFlow

/**
 * [AppearanceSettings] over the preferences, stored under the Flutter
 * build's keys and values, and the website icons opt-in Rust seals in the
 * keyring.
 */
class StoredAppearanceSettings(
    private val preferences: PreferencesStore,
    override val appearance: StateFlow<DernAppearance>,
    private val websiteIcons: WebsiteIcons<*>,
) : AppearanceSettings {
    override fun save(appearance: DernAppearance) = preferences.saveAppearance(appearance.toStoredAppearance())

    override suspend fun websiteIconsEnabled(): Boolean = websiteIcons.refreshEnabled()

    override suspend fun setWebsiteIconsEnabled(enabled: Boolean) = websiteIcons.setEnabled(enabled)
}

/** The settings screens' dependencies, from the container's parts. */
class ContainerSettingsDependencies(
    override val hub: SettingsHubSource,
    override val appearance: AppearanceSettings,
    override val accountSecurity: AccountSecuritySource,
    override val autofill: AutofillSettingsIntents,
    override val trustedApps: TrustedAppsSource,
    override val installedApps: InstalledApps,
    override val lock: LockController,
    override val clipboard: SensitiveClipboard,
) : SettingsDependencies
