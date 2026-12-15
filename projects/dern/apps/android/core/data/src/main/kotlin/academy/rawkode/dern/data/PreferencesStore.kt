package academy.rawkode.dern.data

import android.annotation.SuppressLint
import android.content.Context
import android.content.SharedPreferences
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * The appearance the user chose, as stored: the wire names the Flutter app
 * wrote, read unchanged. `null` where nothing was chosen.
 */
data class StoredAppearance(
    /** The theme preset (`materialYou`, `dern`, `catppuccin`, ...). */
    val themePreset: String? = null,
    /** The dark flavour of the preset (`mocha`, `moon`, ...). */
    val darkFlavor: String? = null,
    /** `system`, `light` or `dark`. */
    val themeMode: String? = null,
)

/**
 * The app's few plain preferences, in `dern_appearance_prefs`, under the
 * keys the Flutter build wrote, so an upgrade keeps them: the appearance,
 * the generator's settings and the contact card's settings (each a JSON
 * document the generator and contact card screens own).
 *
 * Nothing secret is stored here. Website icons are a consent that lives
 * sealed in the keyring (`set_website_icons_enabled`), off after the
 * upgrade; the only consent key here is the Flutter build's
 * `showWebsiteIconsOptIn`, which the native app leaves where it is and does
 * not move into Rust (design-core S17) until the owner decides otherwise
 * (`WebsiteIcons.migrateLegacyOptIn`, unwired). The older
 * `showWebsiteIcons` key was written alongside every
 * appearance change, so it is no evidence of consent: it is ignored and
 * removed when the store opens.
 */
class PreferencesStore(private val preferences: SharedPreferences) {
    private val appearanceState: MutableStateFlow<StoredAppearance>

    init {
        if (preferences.contains(LEGACY_SHOW_WEBSITE_ICONS)) {
            preferences.edit().remove(LEGACY_SHOW_WEBSITE_ICONS).apply()
        }
        appearanceState = MutableStateFlow(readAppearance())
    }

    /** The stored appearance; updates on every [saveAppearance]. */
    val appearance: StateFlow<StoredAppearance> = appearanceState.asStateFlow()

    /** Stores [appearance]; a `null` field removes its key. */
    fun saveAppearance(appearance: StoredAppearance) {
        preferences.edit()
            .putOrRemove(THEME_PRESET, appearance.themePreset)
            .putOrRemove(DARK_FLAVOR, appearance.darkFlavor)
            .putOrRemove(THEME_MODE, appearance.themeMode)
            .apply()
        appearanceState.value = appearance
    }

    /** The generator's settings document, or `null`. */
    fun generatorPreferencesJson(): String? = string(GENERATOR_PREFERENCES_JSON)

    /** Stores the generator's settings document; `null` or blank removes it. */
    fun saveGeneratorPreferencesJson(json: String?) {
        preferences.edit().putOrRemove(GENERATOR_PREFERENCES_JSON, json?.takeIf { it.isNotBlank() }).apply()
    }

    /** The contact card's settings document, or `null`. */
    fun contactCardPreferencesJson(): String? = string(CONTACT_CARD_PREFERENCES_JSON)

    /** Stores the contact card's settings document; `null` or blank removes it. */
    fun saveContactCardPreferencesJson(json: String?) {
        preferences.edit().putOrRemove(CONTACT_CARD_PREFERENCES_JSON, json?.takeIf { it.isNotBlank() }).apply()
    }

    /** Whether the Flutter build's explicit icon opt-in key is still stored, whatever its value. */
    fun hasLegacyWebsiteIconsOptIn(): Boolean = preferences.contains(SHOW_WEBSITE_ICONS_OPT_IN)

    /**
     * Whether the user explicitly opted in to website icons in the Flutter
     * build: only a stored `true` under `showWebsiteIconsOptIn` counts.
     */
    fun legacyWebsiteIconsOptIn(): Boolean =
        try {
            preferences.getBoolean(SHOW_WEBSITE_ICONS_OPT_IN, false)
        } catch (_: ClassCastException) {
            false
        }

    /**
     * Deletes the legacy opt-in once Rust holds the choice. Written at
     * once, not queued: a key left behind would be moved into Rust again
     * after the user turned icons off.
     */
    @SuppressLint("ApplySharedPref")
    fun forgetLegacyWebsiteIconsOptIn() {
        preferences.edit().remove(SHOW_WEBSITE_ICONS_OPT_IN).commit()
    }

    private fun readAppearance() = StoredAppearance(
        themePreset = string(THEME_PRESET),
        darkFlavor = string(DARK_FLAVOR),
        themeMode = string(THEME_MODE),
    )

    /** A stored string, or `null` when it is missing or not a string. */
    private fun string(key: String): String? =
        try {
            preferences.getString(key, null)
        } catch (_: ClassCastException) {
            null
        }

    private fun SharedPreferences.Editor.putOrRemove(key: String, value: String?): SharedPreferences.Editor =
        if (value == null) remove(key) else putString(key, value)

    companion object {
        /** The preferences file, shared with the Flutter build. */
        const val NAME = "dern_appearance_prefs"

        const val THEME_PRESET = "themePreset"
        const val DARK_FLAVOR = "darkFlavor"
        const val THEME_MODE = "themeMode"
        const val SHOW_WEBSITE_ICONS_OPT_IN = "showWebsiteIconsOptIn"
        const val GENERATOR_PREFERENCES_JSON = "generatorPrefsJson"
        const val CONTACT_CARD_PREFERENCES_JSON = "contactCardPrefsJson"

        /** The Flutter build's old key, written without consent: ignored and removed. */
        const val LEGACY_SHOW_WEBSITE_ICONS = "showWebsiteIcons"

        /** The store over the app's private `dern_appearance_prefs`. */
        fun open(context: Context): PreferencesStore =
            PreferencesStore(context.getSharedPreferences(NAME, Context.MODE_PRIVATE))
    }
}
