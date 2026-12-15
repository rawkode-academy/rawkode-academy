package academy.rawkode.dern.transfer

import academy.rawkode.dern.core.ImportDuplicatePolicy
import academy.rawkode.dern.core.ImportSourceFormat

/** The name the format selector shows for each source format. */
val ImportSourceFormat.label: String
    get() = when (this) {
        ImportSourceFormat.ONE_PASSWORD1_PUX -> "1Password (.1pux)"
        ImportSourceFormat.ONE_PASSWORD_CSV -> "1Password CSV"
        ImportSourceFormat.BITWARDEN_JSON -> "Bitwarden JSON"
        ImportSourceFormat.BITWARDEN_CSV -> "Bitwarden CSV"
        ImportSourceFormat.KEE_PASS_KDBX -> "KeePass (.kdbx)"
        ImportSourceFormat.APPLE_PASSWORDS_CSV -> "Apple Passwords CSV"
        ImportSourceFormat.CHROME_CSV -> "Chrome CSV"
        ImportSourceFormat.EDGE_CSV -> "Edge CSV"
        ImportSourceFormat.FIREFOX_CSV -> "Firefox CSV"
        ImportSourceFormat.BROWSER_AUTO_CSV -> "Browser CSV (detect browser)"
        ImportSourceFormat.DOT_ENV -> ".env file"
        ImportSourceFormat.JSON_SECRETS -> "JSON secrets"
        ImportSourceFormat.FIDO_CXF -> "Passkeys (FIDO CXF)"
        ImportSourceFormat.DERN_BACKUP -> "Dern backup (.dern-backup)"
    }

/** Whether the format is encrypted, so the import asks for its password. */
val ImportSourceFormat.needsPassword: Boolean
    get() = this == ImportSourceFormat.KEE_PASS_KDBX || this == ImportSourceFormat.DERN_BACKUP

/** The name the duplicate policy selector shows. */
val ImportDuplicatePolicy.label: String
    get() = when (this) {
        ImportDuplicatePolicy.SKIP -> "Skip duplicates"
        ImportDuplicatePolicy.MERGE -> "Merge into the existing item"
        ImportDuplicatePolicy.CREATE_CONFLICT_COPY -> "Keep both (import a copy)"
        ImportDuplicatePolicy.OVERWRITE -> "Replace the existing item"
    }

/** The duplicate policy an import starts with: nothing existing is changed. */
val DEFAULT_DUPLICATE_POLICY = ImportDuplicatePolicy.CREATE_CONFLICT_COPY

/**
 * The format of an import file, from its content first and then its name.
 * Magic bytes win over the extension, so a renamed archive is still read
 * as what it is: `DERNBKP1` is a Dern backup, the KeePass signature a
 * `.kdbx` database, and a ZIP (`PK`) a 1Password `.1pux` archive. CSV and
 * JSON are told apart by their header. [preferOnePassword] reads an
 * ambiguous CSV as 1Password's (the "Import from 1Password" button).
 *
 * The result only preselects the format selector; Rust parses the data and
 * refuses anything that is not what the user chose.
 */
fun detectImportFormat(
    fileName: String?,
    bytes: ByteArray,
    preferOnePassword: Boolean = false,
): ImportSourceFormat {
    magicFormat(bytes)?.let { return it }
    val name = fileName?.trim()?.lowercase().orEmpty()
    return when {
        name.endsWith(".1pux") -> ImportSourceFormat.ONE_PASSWORD1_PUX
        name.endsWith(".kdbx") -> ImportSourceFormat.KEE_PASS_KDBX
        name.endsWith(".dern-backup") -> ImportSourceFormat.DERN_BACKUP
        name.endsWith(".env") -> ImportSourceFormat.DOT_ENV
        name.endsWith(".json") -> jsonFormat(head(bytes))
        name.endsWith(".csv") -> csvFormat(head(bytes), preferOnePassword)
        else -> contentFormat(head(bytes), preferOnePassword)
    }
}

/** The format of pasted text, which has no name: JSON, `.env` or CSV, by its content. */
fun detectPastedFormat(bytes: ByteArray): ImportSourceFormat = contentFormat(head(bytes), preferOnePassword = false)

private val BACKUP_MAGIC = "DERNBKP1".toByteArray(Charsets.US_ASCII)
private val KDBX_MAGIC = byteArrayOf(0x03, 0xD9.toByte(), 0xA2.toByte(), 0x9A.toByte(), 0x67, 0xFB.toByte(), 0x4B, 0xB5.toByte())
private val ZIP_MAGIC = byteArrayOf(0x50, 0x4B)

/** How much of the data the header checks look at. */
private const val HEAD_BYTES = 4096

private fun ByteArray.startsWith(prefix: ByteArray): Boolean =
    size >= prefix.size && prefix.indices.all { this[it] == prefix[it] }

private fun magicFormat(bytes: ByteArray): ImportSourceFormat? = when {
    bytes.startsWith(BACKUP_MAGIC) -> ImportSourceFormat.DERN_BACKUP
    bytes.startsWith(KDBX_MAGIC) -> ImportSourceFormat.KEE_PASS_KDBX
    bytes.startsWith(ZIP_MAGIC) -> ImportSourceFormat.ONE_PASSWORD1_PUX
    else -> null
}

/** The first bytes as lower-case text, without a byte-order mark. */
private fun head(bytes: ByteArray): String =
    String(bytes, 0, minOf(bytes.size, HEAD_BYTES), Charsets.UTF_8)
        .removePrefix("\uFEFF")
        .trimStart()
        .lowercase()

private fun contentFormat(head: String, preferOnePassword: Boolean): ImportSourceFormat {
    val firstLine = head.lineSequence().firstOrNull { it.isNotBlank() && !it.startsWith("#") }.orEmpty()
    return when {
        head.startsWith("{") || head.startsWith("[") -> jsonFormat(head)
        firstLine.contains('=') && !firstLine.contains(',') -> ImportSourceFormat.DOT_ENV
        else -> csvFormat(head, preferOnePassword)
    }
}

private fun jsonFormat(head: String): ImportSourceFormat = when {
    head.contains("\"exporterrpid\"") || head.contains("\"accounts\"") -> ImportSourceFormat.FIDO_CXF
    head.contains("\"items\"") || head.contains("\"folders\"") || head.contains("\"encrypted\"") ->
        ImportSourceFormat.BITWARDEN_JSON
    else -> ImportSourceFormat.JSON_SECRETS
}

private fun csvFormat(head: String, preferOnePassword: Boolean): ImportSourceFormat {
    val header = head.lineSequence().firstOrNull().orEmpty()
    val columns = header.split(',').map { it.trim().trim('"') }.toSet()
    return when {
        preferOnePassword -> ImportSourceFormat.ONE_PASSWORD_CSV
        "login_uri" in columns -> ImportSourceFormat.BITWARDEN_CSV
        "otpsecret" in columns || "vault" in columns || "category" in columns -> ImportSourceFormat.ONE_PASSWORD_CSV
        else -> ImportSourceFormat.BROWSER_AUTO_CSV
    }
}
