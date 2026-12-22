package academy.rawkode.dern.adapters

import academy.rawkode.dern.data.BoundedBytes
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.DocumentIo
import android.app.Activity
import android.content.ContentResolver
import android.content.Intent
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.InputStream
import java.io.OutputStream

/** The content resolver calls [SafDocumentIo] makes, so tests can watch them. */
interface DocumentResolver {
    /** The name the provider shows for [uri], if any. */
    fun displayName(uri: Uri): String?

    /** A stream of [uri]'s bytes, or `null` when the provider has none. */
    fun openInput(uri: Uri): InputStream?

    /** A stream into [uri] opened with [mode], or `null` when the provider has none. */
    fun openOutput(uri: Uri, mode: String): OutputStream?

    /** Deletes the document [uri]. */
    fun delete(uri: Uri): Boolean
}

/** [DocumentResolver] over the system [ContentResolver]. */
class ContentResolverDocuments(private val resolver: ContentResolver) : DocumentResolver {
    override fun displayName(uri: Uri): String? =
        resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
            val column = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
            if (column >= 0 && cursor.moveToFirst()) cursor.getString(column) else null
        }

    override fun openInput(uri: Uri): InputStream? = resolver.openInputStream(uri)

    override fun openOutput(uri: Uri, mode: String): OutputStream? = resolver.openOutputStream(uri, mode)

    override fun delete(uri: Uri): Boolean = DocumentsContract.deleteDocument(resolver, uri)
}

/**
 * [DocumentIo] over the Storage Access Framework, on the attached activity.
 * - Open reads through a stream that fails at [DocumentIo.MAXIMUM_DOCUMENT_BYTES]
 *   + 1 byte, whatever size the provider reports; it never takes a
 *   persistable permission and never caches the document.
 * - Create only picks; [write] truncates (`"wt"`), so an overwritten
 *   larger file keeps none of its old bytes; [delete] removes a document
 *   an export abandoned, and empties it when the provider cannot delete.
 */
class SafDocumentIo(
    private val host: ActivityHost,
    private val documents: DocumentResolver,
    private val io: CoroutineDispatcher = Dispatchers.IO,
) : DocumentIo {
    override suspend fun pickForCreate(name: String, mimeType: String, localOnly: Boolean): Uri? {
        val result = host.launchForResult(createDocumentIntent(name, mimeType, localOnly), NO_PICKER_TEXT)
        return result.data?.data?.takeIf { result.resultCode == Activity.RESULT_OK }
    }

    override suspend fun write(uri: Uri, bytes: ByteArray): Unit = withContext(io) {
        val output = try {
            documents.openOutput(uri, WRITE_TRUNCATE_MODE)
        } catch (_: Exception) {
            null
        } ?: throw DernFailure.Failed(WRITE_FAILED_TEXT)
        try {
            output.use {
                it.write(bytes)
                it.flush()
            }
        } catch (_: Exception) {
            throw DernFailure.Failed(WRITE_FAILED_TEXT)
        }
    }

    override suspend fun delete(uri: Uri) {
        withContext(io) {
            val deleted = runCatching { documents.delete(uri) }.getOrDefault(false)
            if (!deleted) {
                // A provider that cannot delete still loses what was written.
                runCatching { documents.openOutput(uri, WRITE_TRUNCATE_MODE)?.close() }
            }
        }
    }

    override suspend fun pickForOpen(mimeTypes: List<String>): BoundedBytes? {
        val result = host.launchForResult(openDocumentIntent(mimeTypes), NO_PICKER_TEXT)
        val uri = result.data?.data?.takeIf { result.resultCode == Activity.RESULT_OK } ?: return null
        return withContext(io) { read(uri) }
    }

    private fun read(uri: Uri): BoundedBytes {
        val input = try {
            documents.openInput(uri)
        } catch (_: Exception) {
            null
        } ?: throw DernFailure.Failed(READ_FAILED_TEXT)
        val bytes = input.use { readBounded(it, DocumentIo.MAXIMUM_DOCUMENT_BYTES) }
        val name = runCatching { documents.displayName(uri) }.getOrNull()?.takeIf { it.isNotBlank() }
        return BoundedBytes(name, bytes)
    }

    companion object {
        /** Write, truncating whatever the document held. */
        const val WRITE_TRUNCATE_MODE = "wt"

        internal const val TOO_LARGE_TEXT = "This file is larger than 64 MB."
        internal const val READ_FAILED_TEXT = "The file could not be read."
        internal const val WRITE_FAILED_TEXT = "The file could not be written."
        internal const val NO_PICKER_TEXT = "No app on this device can pick a document."
    }
}

/**
 * The picker for a new document named [name]. With [localOnly] (plaintext
 * exports and decrypted attachments) it asks for local storage, since a
 * cloud provider would upload the document in clear.
 */
internal fun createDocumentIntent(name: String, mimeType: String, localOnly: Boolean): Intent =
    Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
        addCategory(Intent.CATEGORY_OPENABLE)
        type = mimeType
        putExtra(Intent.EXTRA_TITLE, name)
        if (localOnly) putExtra(Intent.EXTRA_LOCAL_ONLY, true)
    }

/** The picker for a document to read, of one of [mimeTypes] (any type when empty). */
internal fun openDocumentIntent(mimeTypes: List<String>): Intent =
    Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
        addCategory(Intent.CATEGORY_OPENABLE)
        type = mimeTypes.singleOrNull() ?: "*/*"
        if (mimeTypes.size > 1) putExtra(Intent.EXTRA_MIME_TYPES, mimeTypes.toTypedArray())
    }

/**
 * Reads [input] whole, failing as soon as it yields more than [limit]
 * bytes. Every buffer it fills is zeroed before it is dropped, so a
 * refused or outgrown read leaves no copy of the document behind.
 */
internal fun readBounded(input: InputStream, limit: Int): ByteArray {
    val chunk = ByteArray(CHUNK_BYTES)
    var buffer = ByteArray(minOf(CHUNK_BYTES, limit + 1))
    var size = 0
    try {
        while (true) {
            val read = input.read(chunk)
            if (read < 0) break
            if (read == 0) continue
            if (read > limit - size) throw DernFailure.Failed(SafDocumentIo.TOO_LARGE_TEXT)
            if (size + read > buffer.size) {
                val grown = buffer.copyOf(minOf(maxOf(buffer.size * 2, size + read), limit))
                buffer.fill(0)
                buffer = grown
            }
            System.arraycopy(chunk, 0, buffer, size, read)
            size += read
        }
        return buffer.copyOf(size)
    } catch (e: DernFailure) {
        throw e
    } catch (_: Exception) {
        throw DernFailure.Failed(SafDocumentIo.READ_FAILED_TEXT)
    } finally {
        chunk.fill(0)
        buffer.fill(0)
    }
}

private const val CHUNK_BYTES = 64 * 1024
