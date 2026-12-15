package academy.rawkode.dern.data

import android.net.Uri
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext

/** What an exported document holds, which decides where the picker may offer to put it. */
enum class DocumentContent(val localOnly: Boolean) {
    /** Encrypted, like a `.dern-backup`: any provider, cloud included, may hold it. */
    Encrypted(localOnly = false),

    /**
     * Unencrypted, like a plaintext or CXF export or a downloaded
     * attachment: the picker is hinted to local storage, because a cloud
     * provider would upload it in clear.
     */
    Plaintext(localOnly = true),
}

/**
 * Exports to a document the user picks, in the one safe order:
 * 1. the user picks the destination ([DocumentIo.pickForCreate]);
 * 2. [produce] runs the re-authentication, the acknowledgement and the
 *    Rust call, and returns the document's bytes;
 * 3. the bytes are written with [DocumentIo.write] (mode `"wt"`) and then
 *    zeroed.
 *
 * When Dern locks at any point (the [lock] epoch changes), or any step
 * fails or is cancelled, the export is abandoned and the document the
 * picker just created is deleted, so no partial or stale file stays
 * behind. A lock surfaces as [DernFailure.Locked].
 *
 * Returns the document, or `null` when the user cancelled the picker.
 */
suspend fun DocumentIo.exportToDocument(
    lock: LockController,
    name: String,
    mimeType: String,
    content: DocumentContent,
    produce: suspend () -> ByteArray,
): Uri? {
    val epoch = lock.lockEpoch.value
    val uri = pickForCreate(name, mimeType, content.localOnly) ?: return null
    var completed = false
    try {
        ensureUnlocked(lock, epoch)
        val bytes = produce()
        try {
            ensureUnlocked(lock, epoch)
            write(uri, bytes)
        } finally {
            bytes.fill(0)
        }
        ensureUnlocked(lock, epoch)
        completed = true
        return uri
    } finally {
        if (!completed) {
            withContext(NonCancellable) {
                try {
                    delete(uri)
                } catch (e: CancellationException) {
                    throw e
                } catch (_: Exception) {
                    // The export's own failure is what the user needs to see.
                }
            }
        }
    }
}

private fun ensureUnlocked(lock: LockController, epoch: Long) {
    if (lock.lockEpoch.value != epoch) throw DernFailure.Locked()
}
