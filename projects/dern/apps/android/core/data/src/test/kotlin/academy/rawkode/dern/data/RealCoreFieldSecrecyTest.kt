package academy.rawkode.dern.data

import academy.rawkode.dern.core.CustomFieldEntry
import academy.rawkode.dern.core.CustomSectionEntry
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemField
import java.io.File
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * Field secrecy (S16) against the real core: [FieldSecrecy] asks the host
 * build of dern-mobile's `is_secret_field` about every field, so an unknown
 * key is secret, a card number is secret whatever the key list says, and a
 * derived field such as `#Database.url` is secret even though `url` is a
 * descriptive key.
 *
 * Run in the same Robolectric sandbox as the other real-core tests: the host
 * library's callback tables are process-wide, so loading the bindings in a
 * second class loader (a plain JUnit test's) would point Rust's lock
 * listener at bindings the sandboxed tests never see.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], manifest = Config.NONE)
class RealCoreFieldSecrecyTest {
    @Before
    fun hostLibraryIsBuilt() {
        val library = File(System.getProperty("uniffi.component.dern_mobile.libraryOverride").orEmpty())
        assertTrue("build the host dern-mobile with scripts/android.sh: missing $library", library.isFile)
    }

    private fun item(kind: String, vararg fields: Pair<String, Boolean>) = ItemDetail(
        itemId = "id",
        name = "item",
        kind = kind,
        vault = "at:space/did:plc:owner/academy.rawkode.dern.vault/personal",
        version = 1uL,
        fields = fields.map { (key, derived) -> ItemField(key = key, value = "value of $key", derived = derived) },
        notes = null,
        needsRotation = false,
        tags = emptyList(),
        favorite = false,
        archived = false,
        trashed = false,
        urls = emptyList(),
        sections = emptyList(),
        attachments = emptyList(),
        createdAt = 0uL,
        updatedAt = 0uL,
        deletedAt = null,
    )

    /** Rust's rule, with a vault that declares nothing more. */
    private val secrecy = FieldSecrecy(
        declaredSecretFields = { _, _ -> emptyList() },
        isSecretField = { kind, key -> BindingsFunctions.isSecretField(kind, key) },
        isSecretCustomField = { kind, fieldKind -> BindingsFunctions.isSecretCustomField(kind, fieldKind) },
    )

    @Test
    fun anUnknownKeyIsSecret() {
        val keys = runBlocking {
            secrecy.secretKeys(item("#Login", "username" to false, "recoveryPhrase" to false, "password" to false))
        }
        assertEquals(setOf("recoveryPhrase", "password"), keys)
    }

    @Test
    fun aCardNumberIsSecretAndItsHolderIsNot() {
        val keys = runBlocking {
            secrecy.secretKeys(item("#CreditCard", "holder" to false, "number" to false, "cvc" to false, "expiry" to false))
        }
        assertEquals(setOf("number", "cvc"), keys)
    }

    @Test
    fun aDerivedDatabaseUrlIsSecret() {
        val keys = runBlocking {
            secrecy.secretKeys(item("#Database", "host" to false, "username" to false, "url" to true))
        }
        assertEquals(setOf("url"), keys)
    }

    @Test
    fun everyEnvValueIsSecretWhateverItsKey() {
        val keys = runBlocking { secrecy.secretKeys(item("#Env", "url" to false, "PATH" to false)) }
        assertEquals(setOf("url", "PATH"), keys)
    }

    @Test
    fun aKeyTheVaultDeclaresSecretIsSecret() {
        val declaring = FieldSecrecy(
            declaredSecretFields = { _, kind -> if (kind == "#Custom") listOf("username") else emptyList() },
            isSecretField = { kind, key -> BindingsFunctions.isSecretField(kind, key) },
            isSecretCustomField = { kind, fieldKind -> BindingsFunctions.isSecretCustomField(kind, fieldKind) },
        )
        val keys = runBlocking { declaring.secretKeys(item("#Custom", "username" to false)) }
        assertEquals(setOf("username"), keys)
    }

    @Test
    fun withoutTheDeclarationsEveryFieldIsSecret() {
        val unreadable = FieldSecrecy(
            declaredSecretFields = { _, _ -> throw DernFailure.Failed("offline") },
            isSecretField = { kind, key -> BindingsFunctions.isSecretField(kind, key) },
            isSecretCustomField = { kind, fieldKind -> BindingsFunctions.isSecretCustomField(kind, fieldKind) },
        )
        val keys = runBlocking { unreadable.secretKeys(item("#Login", "username" to false, "url" to false)) }
        assertEquals(setOf("username", "url"), keys)
    }

    @Test
    fun aKeyRustCannotAnswerForIsSecret() {
        val failing = FieldSecrecy(
            declaredSecretFields = { _, _ -> emptyList() },
            isSecretField = { _, _ -> throw DernFailure.Failed("no") },
            isSecretCustomField = { kind, fieldKind -> BindingsFunctions.isSecretCustomField(kind, fieldKind) },
        )
        val keys = runBlocking { failing.secretKeys(item("#Login", "username" to false)) }
        assertEquals(setOf("username"), keys)
    }

    @Test
    fun theEditorAsksAboutATypesKeysBeforeAnyValueExists() {
        val keys = runBlocking {
            secrecy.secretKeys("vault", "#SshKey", listOf("privateKey", "publicKey", "passphrase", "username"))
        }
        assertEquals(setOf("privateKey", "passphrase"), keys)
    }

    @Test
    fun theEditorTypesEveryKeyAsSecretWithoutTheDeclarations() {
        val unreadable = FieldSecrecy(
            declaredSecretFields = { _, _ -> throw DernFailure.Failed("offline") },
            isSecretField = { kind, key -> BindingsFunctions.isSecretField(kind, key) },
            isSecretCustomField = { kind, fieldKind -> BindingsFunctions.isSecretCustomField(kind, fieldKind) },
        )
        val keys = runBlocking { unreadable.secretKeys("vault", "#Login", listOf("username", "url")) }
        assertEquals(setOf("username", "url"), keys)
    }

    @Test
    fun onlyDescriptiveCustomFieldsAreShown() {
        val kinds = listOf("text", "date", "concealed", "totp", "url", "a kind from a later version")
        val section = CustomSectionEntry("Extra", kinds.map { CustomFieldEntry("label", "value", it) })
        val masked = runBlocking { secrecy.secretCustomKinds(item("#Login").copy(sections = listOf(section))) }
        assertEquals(kinds.drop(2).toSet(), masked)
        assertEquals(
            "every custom field of an #Env item",
            kinds.toSet(),
            runBlocking { secrecy.secretCustomKinds(item("#Env").copy(sections = listOf(section))) },
        )
    }
}
