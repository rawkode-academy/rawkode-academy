package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.LockStage
import academy.rawkode.dern.core.AttachmentSummary
import academy.rawkode.dern.core.CustomFieldEntry
import academy.rawkode.dern.core.CustomSectionEntry
import academy.rawkode.dern.core.FieldSpec
import academy.rawkode.dern.core.FieldTier
import academy.rawkode.dern.core.GeneratedSecretInfo
import academy.rawkode.dern.core.GeneratorStrengthInfo
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemField
import academy.rawkode.dern.core.ItemHistoryVersion
import academy.rawkode.dern.core.ItemTypeInfo
import academy.rawkode.dern.core.ItemVersionDiffEntry
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.RichItemInput
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.core.SshKeyAlgorithm
import academy.rawkode.dern.core.SshKeyCheck
import academy.rawkode.dern.core.TotpCode
import academy.rawkode.dern.core.UnlockOrigin
import academy.rawkode.dern.core.UrlBindingEntry
import academy.rawkode.dern.data.BoundedBytes
import academy.rawkode.dern.data.CopiedClip
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.DocumentIo
import academy.rawkode.dern.data.EditedItem
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.SensitiveClipboard
import android.net.Uri
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

const val VAULT = "at:space/did:plc:owner/academy.rawkode.dern.vault/personal"
const val PASSWORD = "hunter2-hunter2"
const val CARD_NUMBER = "4111 1111 1111 1111"
const val RECOVERY_CODE = "abcd-efgh-ijkl"
const val TOTP_SECRET = "JBSWY3DPEHPK3PXP"
const val NOTES = "the vault door code is 1234"
const val OLD_PRIVATE_KEY = "-----BEGIN OPENSSH PRIVATE KEY-----\nnever-a-keypair\n-----END OPENSSH PRIVATE KEY-----\n"
const val NEW_PRIVATE_KEY = "-----BEGIN OPENSSH PRIVATE KEY-----\nnew-keypair\n-----END OPENSSH PRIVATE KEY-----\n"

/** An `#SshKey` item as the Flutter generator left it: a post-quantum public key and a private key that never matched it. */
fun sshKeyDetail() = loginDetail(
    kind = "#SshKey",
    fields = listOf(
        ItemField("privateKey", OLD_PRIVATE_KEY, false),
        ItemField("publicKey", "ssh-mldsa44-ed25519 AAAAOLD alice@laptop", false),
        ItemField("passphrase", "old passphrase", false),
    ),
)

/** A login with a password, a TOTP secret, a URL, a custom section, notes and one attachment. */
fun loginDetail(
    favorite: Boolean = false,
    archived: Boolean = false,
    needsRotation: Boolean = false,
    kind: String = "#Login",
    fields: List<ItemField> = listOf(
        ItemField("username", "alice", false),
        ItemField("password", PASSWORD, false),
        ItemField("totp", TOTP_SECRET, false),
        ItemField("recoveryEmail", "alice@backup.example", false),
    ),
) = ItemDetail(
    itemId = "forge",
    name = "Forge",
    kind = kind,
    vault = VAULT,
    version = 3uL,
    fields = fields,
    notes = NOTES,
    needsRotation = needsRotation,
    tags = listOf("work"),
    favorite = favorite,
    archived = archived,
    trashed = false,
    urls = listOf(UrlBindingEntry("https://forge.example", "domain", null)),
    sections = listOf(
        CustomSectionEntry(
            "Extra",
            listOf(
                CustomFieldEntry("Recovery code", RECOVERY_CODE, "concealed"),
                CustomFieldEntry("Backup authenticator", TOTP_SECRET, "totp"),
            ),
        ),
    ),
    attachments = listOf(AttachmentSummary("blob-1", "keys.txt", "text/plain", 2_048uL)),
    createdAt = 0uL,
    updatedAt = 1_700_000_000uL,
    deletedAt = null,
)

/**
 * An [ItemDetailSource] that records its calls. Field secrecy follows the
 * shape of Rust's rule (descriptive keys public, everything else secret);
 * the real rule is tested against the core in `:core:data`.
 */
class FakeItemDetailSource(var detail: ItemDetail = loginDetail()) : ItemDetailSource {
    val calls = mutableListOf<String>()
    var publicKeys = setOf("username", "url", "holder", "email")
    var types: List<ItemTypeInfo> = listOf(
        ItemTypeInfo(
            kind = "#Login",
            description = "",
            fields = listOf(
                spec("username", FieldTier.PRIMARY),
                spec("password", FieldTier.PRIMARY),
                spec("totp", FieldTier.PRIMARY),
                spec("recoveryEmail", FieldTier.SECONDARY),
            ),
            open = false,
        ),
    )
    var history: List<ItemHistoryVersion> = listOf(version(3uL), version(2uL), version(1uL))
    var diff: List<ItemVersionDiffEntry> = emptyList()
    var download: ByteArray = "decrypted".toByteArray()
    var trashFailure: DernFailure? = null
    var totpFailure: DernFailure? = null
    var onItem: (() -> Unit)? = null
    var beforeDownload: (() -> Unit)? = null
    val uploads = mutableListOf<Triple<String, String, ByteArray>>()
    val uploadedCopies = mutableListOf<ByteArray>()
    val saved = mutableListOf<RichItemInput>()
    var totpCalls = 0

    override suspend fun item(vault: String, itemId: String): ItemDetail {
        calls += "item"
        onItem?.invoke()
        return detail
    }

    override suspend fun vaultName(vault: String): String? = "Personal"

    override suspend fun itemTypes(vault: String): List<ItemTypeInfo> {
        calls += "itemTypes"
        return types
    }

    override suspend fun secretKeys(item: ItemDetail): Set<String> =
        item.fields.map { it.key }.filter { it.derived(item) || it !in publicKeys }.toSet()

    override suspend fun secretCustomKinds(item: ItemDetail): Set<String> = setOf("concealed", "totp", "url", "reference")

    private fun String.derived(item: ItemDetail) = item.fields.first { it.key == this }.derived

    override suspend fun totpNow(secret: String): TotpCode {
        totpCalls += 1
        totpFailure?.let { throw it }
        return TotpCode(code = "123456", period = 30uL, remaining = 17uL)
    }

    override suspend fun setFavorite(vault: String, itemId: String, favorite: Boolean) {
        calls += "setFavorite:$favorite"
        detail = detail.copy(favorite = favorite)
    }

    override suspend fun setArchived(vault: String, itemId: String, archived: Boolean) {
        calls += "setArchived:$archived"
        detail = detail.copy(archived = archived)
    }

    override suspend fun trash(vault: String, itemId: String) {
        calls += "trash"
        trashFailure?.let { throw it }
    }

    override suspend fun history(vault: String, itemId: String): List<ItemHistoryVersion> {
        calls += "history"
        return history
    }

    override suspend fun versionDiff(
        vault: String,
        itemId: String,
        fromVersion: ULong,
        toVersion: ULong,
    ): List<ItemVersionDiffEntry> {
        calls += "diff:$fromVersion->$toVersion"
        return diff
    }

    override suspend fun restoreVersion(vault: String, itemId: String, version: ULong): ItemDetail {
        calls += "restore:$version"
        return detail
    }

    override suspend fun uploadAttachment(
        vault: String,
        itemId: String,
        filename: String,
        mimeType: String,
        data: ByteArray,
    ): AttachmentSummary {
        calls += "upload"
        uploads += Triple(filename, mimeType, data)
        uploadedCopies += data.copyOf()
        return AttachmentSummary("blob-new", filename, mimeType, data.size.toULong())
    }

    override suspend fun downloadAttachment(vault: String, itemId: String, blobId: String): ByteArray {
        calls += "download:$blobId"
        beforeDownload?.invoke()
        return download
    }

    override suspend fun deleteAttachment(vault: String, itemId: String, blobId: String) {
        calls += "deleteAttachment:$blobId"
    }

    override suspend fun saveItem(edited: EditedItem, input: RichItemInput): ItemDetail {
        calls += "save"
        saved += input
        return detail.copy(name = input.name)
    }

    /** What Rust says of the `#SshKey` item; replaced by a usable pair once a new key is saved. */
    var sshKeyCheck: SshKeyCheck = SshKeyCheck.NOT_CHECKED
    val generatedSshKeys = mutableListOf<Pair<SshKeyAlgorithm, String>>()

    override suspend fun checkSshKey(vault: String, itemId: String): SshKeyCheck {
        calls += "checkSshKey"
        return if (saved.isEmpty()) sshKeyCheck else SshKeyCheck.KEYPAIR
    }

    override suspend fun generateSshKey(algorithm: SshKeyAlgorithm, comment: String): GeneratedSecretInfo {
        calls += "generateSshKey"
        generatedSshKeys += algorithm to comment
        return GeneratedSecretInfo(
            kind = "sshKey",
            value = NEW_PRIVATE_KEY,
            publicValue = "ssh-mldsa44-ed25519 AAAANEW $comment".trim(),
            fingerprint = "SHA256:new",
            strength = GeneratorStrengthInfo(256.0, 256.0, 256.0, "strong", 0u),
        )
    }

    companion object {
        fun spec(key: String, tier: FieldTier) =
            FieldSpec(key = key, required = false, secret = false, multiline = false, hint = null, tier = tier)

        fun version(number: ULong) = ItemHistoryVersion(
            version = number,
            authorDid = "did:plc:owner",
            authorDevice = "phone",
            updatedAt = 1_700_000_000uL + number,
            name = "Forge",
            kind = "#Login",
            fields = listOf(ItemField("password", "$PASSWORD-v$number", false)),
            notes = NOTES,
            tags = emptyList(),
            favorite = false,
            archived = false,
            trashed = false,
            deleted = false,
            urls = emptyList(),
            sections = emptyList(),
            attachments = emptyList(),
        )
    }
}

/** A [SensitiveClipboard] that records how each copy was asked for. */
class RecordingClipboard : SensitiveClipboard {
    val copies = mutableListOf<String>()
    /** Set to act as if a secret clip is live after each copy. */
    override val expiry = MutableStateFlow<Long?>(null)
    val described = mutableListOf<CopiedClip>()

    override fun describe(clip: CopiedClip) {
        described += clip
    }

    override suspend fun copyField(vault: String, item: String, field: String) {
        copies += "field:$field"
    }

    override suspend fun copySectionField(
        vault: String,
        item: String,
        section: Int,
        field: Int,
        sectionTitle: String,
        label: String,
    ) {
        copies += "section:$section:$field:$sectionTitle:$label"
    }

    override suspend fun copySecret(kind: SecretCopyKind, value: String) {
        copies += "secret:$kind:$value"
    }

    override suspend fun copyPublic(value: String) {
        copies += "public:$value"
    }

    override suspend fun clearNow() = Unit

    override suspend fun refresh() = Unit
}

/** A lock whose epoch the test moves. */
class FakeLockController : LockController {
    override val lockEpoch = MutableStateFlow(0L)
    override val screenCaptureAllowed: StateFlow<Boolean> = MutableStateFlow(false)

    fun lock() {
        lockEpoch.value += 1
    }

    override fun allowScreenCapture(allowed: Boolean) = Unit

    override fun lockNow(reason: LockReason) = lock()

    override fun registerLockHook(stage: LockStage, name: String, hook: () -> Unit) = AutoCloseable {}

    override fun onUnlocked(origin: UnlockOrigin) = Unit

    override fun onAccountReset() = lock()
}

/** The Storage Access Framework, recording what the item detail asked of it. */
class FakeItemDocuments : DocumentIo {
    val steps = mutableListOf<String>()
    var picked: Uri? = Uri.parse("content://documents/document/picked")
    var created: Triple<String, String, Boolean>? = null
    var written: ByteArray? = null
    var writtenArray: ByteArray? = null
    var opened: BoundedBytes? = null
    var openedTypes: List<String>? = null

    override suspend fun pickForCreate(name: String, mimeType: String, localOnly: Boolean): Uri? {
        steps += "pickForCreate"
        created = Triple(name, mimeType, localOnly)
        return picked
    }

    override suspend fun write(uri: Uri, bytes: ByteArray) {
        steps += "write"
        writtenArray = bytes
        written = bytes.copyOf()
    }

    override suspend fun delete(uri: Uri) {
        steps += "delete"
    }

    override suspend fun pickForOpen(mimeTypes: List<String>): BoundedBytes? {
        steps += "pickForOpen"
        openedTypes = mimeTypes
        return opened
    }
}

/** A navigator that records where the item detail sent the user. */
class RecordingItemNavigator : ItemDetailNavigator {
    val events = mutableListOf<String>()

    override fun editItem(vault: String, itemId: String) {
        events += "edit:$itemId"
    }

    override fun close() {
        events += "close"
    }

    override fun onSessionExpired() {
        events += "session-expired"
    }
}

/** The item detail's dependencies over the fakes. */
class FakeItemDetail(
    val source: FakeItemDetailSource = FakeItemDetailSource(),
    val clipboard: RecordingClipboard = RecordingClipboard(),
    val documents: FakeItemDocuments = FakeItemDocuments(),
    val lock: FakeLockController = FakeLockController(),
    val picker: FakeContactPicker = FakeContactPicker(),
    val links: MemoryContactCardLinks = MemoryContactCardLinks(),
) {
    val dependencies = ItemDetailDependencies(source, clipboard, documents, lock, picker, links)
}
