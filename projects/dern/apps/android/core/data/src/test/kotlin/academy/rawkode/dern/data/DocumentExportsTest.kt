package academy.rawkode.dern.data

import academy.rawkode.dern.core.LockReason
import android.net.Uri
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * An export picks first, writes last, and deletes the document whenever
 * the steps between did not all complete (S20).
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], manifest = Config.NONE)
class DocumentExportsTest {
    private val destination: Uri = Uri.parse("content://documents/document/export")
    private val recorder = Recorder()
    private val lock = FakeLockController(recorder)

    private class RecordingDocuments(
        private val picked: Uri?,
        private val failWrite: Exception? = null,
        private val duringWrite: () -> Unit = {},
        private val duringPick: () -> Unit = {},
    ) : DocumentIo {
        val steps = mutableListOf<String>()
        var localOnly: Boolean? = null
        var written: ByteArray? = null
        var writtenArray: ByteArray? = null

        override suspend fun pickForCreate(name: String, mimeType: String, localOnly: Boolean): Uri? {
            steps += "pick:$name:$mimeType"
            this.localOnly = localOnly
            duringPick()
            return picked
        }

        override suspend fun write(uri: Uri, bytes: ByteArray) {
            steps += "write"
            writtenArray = bytes
            written = bytes.copyOf()
            duringWrite()
            failWrite?.let { throw it }
        }

        override suspend fun delete(uri: Uri) {
            steps += "delete"
        }

        override suspend fun pickForOpen(mimeTypes: List<String>): BoundedBytes? = null
    }

    private fun export(
        documents: RecordingDocuments,
        content: DocumentContent = DocumentContent.Plaintext,
        produce: suspend () -> ByteArray,
    ): Uri? = runBlocking {
        documents.exportToDocument(lock, "dern-export.csv", "text/csv", content, produce)
    }

    @Test
    fun theDestinationIsPickedBeforeTheExportRunsAndTheBytesAreWrittenThenWiped() {
        val documents = RecordingDocuments(destination)
        val result = export(documents) {
            documents.steps += "produce"
            byteArrayOf(1, 2, 3)
        }

        assertSame(destination, result)
        assertEquals(listOf("pick:dern-export.csv:text/csv", "produce", "write"), documents.steps)
        assertArrayEquals(byteArrayOf(1, 2, 3), documents.written)
        assertArrayEquals(byteArrayOf(0, 0, 0), documents.writtenArray)
    }

    @Test
    fun aPlaintextExportAsksForALocalDocumentAndAnEncryptedOneDoesNot() {
        val plaintext = RecordingDocuments(destination)
        export(plaintext, DocumentContent.Plaintext) { byteArrayOf(1) }
        assertEquals(true, plaintext.localOnly)

        val encrypted = RecordingDocuments(destination)
        export(encrypted, DocumentContent.Encrypted) { byteArrayOf(1) }
        assertEquals(false, encrypted.localOnly)
    }

    @Test
    fun aCancelledPickerRunsNoExport() {
        val documents = RecordingDocuments(picked = null)
        val result = export(documents) { fail("nothing to export into"); ByteArray(0) }

        assertNull(result)
        assertEquals(listOf("pick:dern-export.csv:text/csv"), documents.steps)
    }

    @Test
    fun aFailedExportDeletesTheCreatedDocument() {
        val documents = RecordingDocuments(destination)
        try {
            export(documents) { throw DernFailure.Failed("Re-authentication failed.") }
            fail("the export failed")
        } catch (e: DernFailure.Failed) {
            assertEquals("Re-authentication failed.", e.userMessage)
        }
        assertEquals(listOf("pick:dern-export.csv:text/csv", "delete"), documents.steps)
    }

    @Test
    fun aFailedWriteDeletesTheCreatedDocument() {
        val documents = RecordingDocuments(destination, failWrite = DernFailure.Failed("The file could not be written."))
        val bytes = byteArrayOf(9, 9)
        try {
            export(documents) { bytes }
            fail("the write failed")
        } catch (_: DernFailure.Failed) {
        }
        assertEquals(listOf("pick:dern-export.csv:text/csv", "write", "delete"), documents.steps)
        assertArrayEquals(byteArrayOf(0, 0), bytes)
    }

    @Test
    fun aLockWhileTheExportRunsAbandonsItAndDeletesTheDocument() {
        val documents = RecordingDocuments(destination)
        try {
            export(documents) {
                lock.lockNow(LockReason.IDLE)
                byteArrayOf(5)
            }
            fail("the export was interrupted by a lock")
        } catch (_: DernFailure.Locked) {
        }
        assertEquals(listOf("pick:dern-export.csv:text/csv", "delete"), documents.steps)
    }

    @Test
    fun aLockWhileTheDocumentIsWrittenDeletesIt() {
        val documents = RecordingDocuments(
            destination,
            duringWrite = { lock.lockNow(LockReason.OS_LOCKED) },
        )
        try {
            export(documents) { byteArrayOf(5) }
            fail("the write was interrupted by a lock")
        } catch (_: DernFailure.Locked) {
        }
        assertEquals(listOf("pick:dern-export.csv:text/csv", "write", "delete"), documents.steps)
    }

    @Test
    fun aLockWhileThePickerWasOpenRunsNoExport() {
        val documents = RecordingDocuments(destination, duringPick = { lock.lockNow(LockReason.BACKGROUND) })
        try {
            export(documents) {
                fail("no export after a lock")
                ByteArray(0)
            }
            fail("the picker returned after a lock")
        } catch (_: DernFailure.Locked) {
        }
        assertEquals(listOf("pick:dern-export.csv:text/csv", "delete"), documents.steps)
    }

    @Test
    fun aCancelledExportStillDeletesTheDocument() {
        val documents = RecordingDocuments(destination)
        try {
            export(documents) { throw CancellationException("screen closed") }
            fail("the export was cancelled")
        } catch (_: CancellationException) {
        }
        assertTrue("delete" in documents.steps)
    }
}
