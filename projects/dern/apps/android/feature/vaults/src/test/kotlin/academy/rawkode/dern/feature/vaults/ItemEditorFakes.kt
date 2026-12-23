package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.FieldSpec
import academy.rawkode.dern.core.FieldTier
import academy.rawkode.dern.core.GeneratedSecretInfo
import academy.rawkode.dern.core.GeneratorStrengthInfo
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemField
import academy.rawkode.dern.core.ItemTypeInfo
import academy.rawkode.dern.core.PendingWriteSummary
import academy.rawkode.dern.core.RichItemInput
import academy.rawkode.dern.core.SshKeyAlgorithm
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.EditedItem
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.MutableStateFlow

const val GENERATED_PASSWORD = "generated-Password-1"
const val OFFERED_PASSWORD = "offered-Password-1"
const val GENERATED_PIN = "482913"
const val PRIVATE_KEY = "-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----"
const val MLDSA_PUBLIC_KEY = "ssh-mldsa44-ed25519 AAAAmldsa alice@phone"
const val ED25519_PUBLIC_KEY = "ssh-ed25519 AAAAed alice@phone"
const val ENV_SECRET = "s3cr3t-token-value"

private fun spec(key: String, secret: Boolean, tier: FieldTier = FieldTier.PRIMARY, required: Boolean = false, multiline: Boolean = false) =
    FieldSpec(key = key, required = required, secret = secret, multiline = multiline, hint = null, tier = tier)

/** The core types the editor tests use, shaped as Rust reports them. */
val EDITOR_TYPES = listOf(
    ItemTypeInfo(
        kind = "#Login",
        description = "A website or app sign-in",
        fields = listOf(
            spec("username", secret = false),
            spec("password", secret = true),
            spec("url", secret = false, tier = FieldTier.SECONDARY),
            spec("totp", secret = true, tier = FieldTier.SECONDARY),
            spec("recoveryEmail", secret = false, tier = FieldTier.TERTIARY),
        ),
        open = false,
    ),
    ItemTypeInfo(
        kind = SSH_KEY_KIND,
        description = "An SSH keypair",
        fields = listOf(
            spec(PRIVATE_KEY_FIELD, secret = true, required = true, multiline = true),
            spec(PUBLIC_KEY_FIELD, secret = false),
            spec("passphrase", secret = true, tier = FieldTier.SECONDARY),
        ),
        open = false,
    ),
    ItemTypeInfo(kind = "#Env", description = "Environment variables", fields = emptyList(), open = true),
    ItemTypeInfo(
        kind = "#Server",
        description = "A server",
        fields = listOf(spec("host", secret = false), spec("pin", secret = true)),
        open = false,
    ),
)

/** Rust's short list of descriptive keys, which are the only public ones. */
private val PublicKeys = setOf("username", "email", "user", "url", "website", "host", "hostname", "port", "name")

/** An [ItemEditorSource] that records saves; secrecy follows the shape of Rust's rule. */
class FakeItemEditorSource(
    var types: List<ItemTypeInfo> = EDITOR_TYPES,
    var item: ItemDetail? = loginDetail(),
) : ItemEditorSource {
    val calls = mutableListOf<String>()
    val saves = mutableListOf<Triple<String, EditedItem?, RichItemInput>>()
    var saveFailure: DernFailure? = null
    var saveGate: CompletableDeferred<Unit>? = null

    /** Whether a save can be published at once: false is offline. */
    var publishes = true

    /** The files attached, by name, with a copy of their bytes. */
    val attached = mutableListOf<Pair<String, String>>()

    /** The names of files that cannot be attached. */
    val refused = mutableSetOf<String>()
    var attachGate: CompletableDeferred<Unit>? = null

    /** The types of a vault other than [VAULT], when it has its own. */
    val typesOf = mutableMapOf<String, List<ItemTypeInfo>>()

    override suspend fun writableVaults(): List<VaultSummary> = listOf(vault("personal"), vault("work"))

    override suspend fun itemTypes(vault: String): List<ItemTypeInfo> {
        calls += "itemTypes"
        return typesOf[vault] ?: types
    }

    override suspend fun item(vault: String, itemId: String): ItemDetail {
        calls += "item"
        return item ?: throw DernFailure.Failed("no such item")
    }

    override suspend fun secretKeys(vault: String, kind: String, keys: Collection<String>): Set<String> {
        calls += "secretKeys $kind"
        return keys.filterTo(LinkedHashSet()) { kind == "#Env" || it !in PublicKeys }
    }

    override suspend fun save(vault: String, edited: EditedItem?, input: RichItemInput): PendingWriteSummary {
        calls += "save"
        saveGate?.await()
        saveFailure?.let { throw it }
        saves += Triple(vault, edited, input)
        return PendingWriteSummary("write", vault, "Personal", edited?.itemId ?: "new-item", input.name, "upsert", edited?.version, 0uL, null)
    }

    override suspend fun publish(write: PendingWriteSummary): Boolean {
        calls += "publish ${write.id}"
        return publishes
    }

    override suspend fun attach(write: PendingWriteSummary, filename: String, mimeType: String, data: ByteArray) {
        calls += "attach ${write.itemId}"
        attachGate?.await()
        if (filename in refused) throw DernFailure.Failed("The file was refused.")
        attached += filename to String(data)
    }
}

/** An [ItemSecretGenerator] that answers with fixed values and records what it was asked. */
class FakeItemSecretGenerator : ItemSecretGenerator {
    /** What the user asked for. */
    val generations = mutableListOf<Pair<FieldGeneration, String?>>()

    /** What the editor made on its own, outside the history. */
    val offers = mutableListOf<FieldGeneration>()
    val keypairs = mutableListOf<Pair<SshKeyAlgorithm, String>>()
    var defaults = SshKeyDefaults(SshKeyAlgorithm.MLDSA44_ED25519, "alice@phone")

    override fun sshDefaults(): SshKeyDefaults = defaults

    override fun describe(generator: FieldGenerator): String = "saved ${generator.label}"

    override suspend fun generate(generation: FieldGeneration, domain: String?, record: Boolean): GeneratedSecretInfo {
        if (record) generations += generation to domain else offers += generation
        val value = when {
            !record -> OFFERED_PASSWORD
            generation == FieldGeneration.Of(FieldGenerator.Pin) -> GENERATED_PIN
            else -> GENERATED_PASSWORD
        }
        return GeneratedSecretInfo("password", value, null, null, strength)
    }

    override suspend fun generateSshKey(algorithm: SshKeyAlgorithm, comment: String): GeneratedSecretInfo {
        keypairs += algorithm to comment
        val public = if (algorithm == SshKeyAlgorithm.MLDSA44_ED25519) MLDSA_PUBLIC_KEY else ED25519_PUBLIC_KEY
        return GeneratedSecretInfo("sshKey", PRIVATE_KEY, public, "SHA256:fingerprint", strength)
    }

    private val strength = GeneratorStrengthInfo(128.0, 100.0, 120.0, "strong", 64u)
}

/** The editor's dependencies over the fakes, with a lock epoch the test moves. */
class FakeItemEditor(
    val source: FakeItemEditorSource = FakeItemEditorSource(),
    val generator: FakeItemSecretGenerator = FakeItemSecretGenerator(),
) {
    val documents = FakeItemDocuments()
    val lockEpoch = MutableStateFlow(0L)
    val dependencies = ItemEditorDependencies(source, generator, documents, lockEpoch)
}

/** An `#Env` item with one variable. */
fun envDetail() = loginDetail(kind = "#Env", fields = listOf(ItemField("API_TOKEN", ENV_SECRET, false)))
