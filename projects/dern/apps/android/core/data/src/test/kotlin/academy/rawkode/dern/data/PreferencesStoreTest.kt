package academy.rawkode.dern.data

import android.content.Context
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import java.io.File

/**
 * [PreferencesStore] over the very file the Flutter build wrote: the
 * fixtures are `dern_appearance_prefs.xml` as its DernBridgePlugin left it,
 * dropped where Android keeps shared preferences before the store opens.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], manifest = Config.NONE)
class PreferencesStoreTest {
    private val context: Context
        get() = RuntimeEnvironment.getApplication()

    /** Installs the fixture [name] as the app's `dern_appearance_prefs` and opens the store over it. */
    private fun storeFrom(name: String): PreferencesStore {
        val fixture = javaClass.classLoader!!.getResourceAsStream("preferences/$name")!!.use { it.readBytes() }
        val directory = File(context.dataDir, "shared_prefs").apply { mkdirs() }
        File(directory, "${PreferencesStore.NAME}.xml").writeBytes(fixture)
        return PreferencesStore.open(context)
    }

    private fun stored() = context.getSharedPreferences(PreferencesStore.NAME, Context.MODE_PRIVATE)

    @Test
    fun theFlutterBuildsValuesAreReadUnchanged() {
        val store = storeFrom("flutter-opted-in.xml")

        assertEquals(StoredAppearance("catppuccin", "frappe", "dark"), store.appearance.value)
        assertTrue(store.generatorPreferencesJson()!!.startsWith("{\"defaultKind\":\"passphrase\",\"passwordLength\":24,"))
        assertEquals(
            "{\"vault\":\"at://did:plc:example/academy.rawkode.dern.vault/self\",\"item\":\"3kexample\"," +
                "\"contactUri\":\"content://com.android.contacts/contacts/lookup/0r1/1\"}",
            store.contactCardPreferencesJson(),
        )
        assertTrue(store.hasLegacyWebsiteIconsOptIn())
        assertTrue(store.legacyWebsiteIconsOptIn())
    }

    @Test
    fun aLegacyShowWebsiteIconsAloneLeavesIconsOffAndIsRemoved() {
        val store = storeFrom("flutter-legacy-icons-only.xml")

        assertFalse(store.hasLegacyWebsiteIconsOptIn())
        assertFalse(store.legacyWebsiteIconsOptIn())
        assertFalse(stored().contains(PreferencesStore.LEGACY_SHOW_WEBSITE_ICONS))
        // The rest of the file is untouched.
        assertEquals(StoredAppearance("nord", null, "system"), store.appearance.value)
    }

    @Test
    fun anExplicitFalseOptInIsNoConsent() {
        stored().edit().putBoolean(PreferencesStore.SHOW_WEBSITE_ICONS_OPT_IN, false).commit()
        val store = PreferencesStore.open(context)

        assertTrue(store.hasLegacyWebsiteIconsOptIn())
        assertFalse(store.legacyWebsiteIconsOptIn())
    }

    @Test
    fun aMistypedValueReadsAsUnset() {
        stored().edit()
            .putString(PreferencesStore.SHOW_WEBSITE_ICONS_OPT_IN, "true")
            .putInt(PreferencesStore.THEME_PRESET, 3)
            .commit()
        val store = PreferencesStore.open(context)

        assertFalse(store.legacyWebsiteIconsOptIn())
        assertNull(store.appearance.value.themePreset)
    }

    @Test
    fun forgettingTheOptInDeletesTheKey() {
        val store = storeFrom("flutter-opted-in.xml")

        store.forgetLegacyWebsiteIconsOptIn()

        assertFalse(store.hasLegacyWebsiteIconsOptIn())
        assertFalse(stored().contains(PreferencesStore.SHOW_WEBSITE_ICONS_OPT_IN))
    }

    @Test
    fun savesUseTheFlutterKeysAndNullRemoves() {
        val store = PreferencesStore.open(context)

        store.saveAppearance(StoredAppearance("rosePine", "moon", "light"))
        store.saveGeneratorPreferencesJson("{\"passwordLength\":20}")
        store.saveContactCardPreferencesJson("{}")

        assertEquals("rosePine", stored().getString("themePreset", null))
        assertEquals("moon", stored().getString("darkFlavor", null))
        assertEquals("light", stored().getString("themeMode", null))
        assertEquals("{\"passwordLength\":20}", stored().getString("generatorPrefsJson", null))
        assertEquals("{}", stored().getString("contactCardPrefsJson", null))
        assertEquals(StoredAppearance("rosePine", "moon", "light"), store.appearance.value)

        store.saveAppearance(StoredAppearance(themePreset = "dern"))
        store.saveGeneratorPreferencesJson(" ")
        store.saveContactCardPreferencesJson(null)

        assertFalse(stored().contains("darkFlavor"))
        assertFalse(stored().contains("themeMode"))
        assertFalse(stored().contains("generatorPrefsJson"))
        assertFalse(stored().contains("contactCardPrefsJson"))
        // A reopened store reads what was saved.
        assertEquals(StoredAppearance(themePreset = "dern"), PreferencesStore.open(context).appearance.value)
    }
}
