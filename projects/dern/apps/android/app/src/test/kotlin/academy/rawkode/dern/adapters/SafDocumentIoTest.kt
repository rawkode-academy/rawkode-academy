package academy.rawkode.dern.adapters

import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.data.BoundedBytes
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.DocumentContent
import academy.rawkode.dern.data.DocumentIo
import academy.rawkode.dern.data.exportToDocument
import academy.rawkode.dern.root.FakeLockController
import academy.rawkode.dern.root.RecordingForeignActivities
import android.app.Activity
import android.app.Application
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.Looper
import androidx.fragment.app.FragmentActivity
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream

/**
 * Documents are read through a bounded stream, written with truncation,
 * deleted when an export does not complete, and plaintext goes to a
 * picker hinted to local storage (S20).
 */
@RunWith(AndroidJUnit4::class)
@Config(application = Application::class)
@OptIn(ExperimentalCoroutinesApi::class)
class SafDocumentIoTest {
    private val document: Uri = Uri.parse("content://com.android.providers.downloads.documents/document/42")
    private val foreignActivities = RecordingForeignActivities()
    private val host = ActivityHost(foreignActivities)

    /** An in-memory provider that records the calls a document gets. */
    private class FakeDocuments(
        var content: () -> InputStream? = { null },
        val name: String? = "vault.csv",
        val deletable: Boolean = true,
        val failWrites: Boolean = false,
        val onWrite: () -> Unit = {},
    ) : DocumentResolver {
        val calls = mutableListOf<String>()
        val written = ByteArrayOutputStream()

        override fun displayName(uri: Uri): String? = name

        override fun openInput(uri: Uri): InputStream? = content()

        override fun openOutput(uri: Uri, mode: String): OutputStream {
            calls += "open:$mode"
            written.reset()
            return object : OutputStream() {
                override fun write(byte: Int) {
                    onWrite()
                    if (failWrites) throw IOException("disk full")
                    written.write(byte)
                }

                override fun write(bytes: ByteArray, offset: Int, length: Int) {
                    onWrite()
                    if (failWrites) throw IOException("disk full")
                    written.write(bytes, offset, length)
                }
            }
        }

        override fun delete(uri: Uri): Boolean {
            calls += "delete"
            return deletable
        }
    }

    /** A stream of [length] bytes that never holds them all. */
    private fun streamOf(length: Long): InputStream = object : InputStream() {
        var remaining = length

        override fun read(): Int = if (remaining-- > 0) 1 else -1

        override fun read(buffer: ByteArray, offset: Int, count: Int): Int {
            if (remaining <= 0) return -1
            val read = minOf(count.toLong(), remaining).toInt()
            buffer.fill(1, offset, offset + read)
            remaining -= read
            return read
        }
    }

    private fun io(documents: FakeDocuments) = SafDocumentIo(host, documents, Dispatchers.Unconfined)

    private fun attachedActivity(): FragmentActivity =
        Robolectric.buildActivity(FragmentActivity::class.java).setup().get().also(host::attach)

    /** Starts [block] on the main thread and returns once it launched its picker. */
    private fun <T> startOnMain(block: suspend () -> T): Deferred<T> {
        val deferred = CoroutineScope(Dispatchers.Main.immediate).async { block() }
        shadowOf(Looper.getMainLooper()).idle()
        return deferred
    }

    private fun answer(activity: FragmentActivity, resultCode: Int, data: Intent?): Intent {
        val launched = shadowOf(activity).nextStartedActivityForResult
        shadowOf(activity).receiveResult(launched.intent, resultCode, data)
        shadowOf(Looper.getMainLooper()).idle()
        return launched.intent
    }

    @Test
    fun thePickerIsAnnouncedAsAForeignActivityUntilItsResultArrives() {
        val activity = attachedActivity()

        val picked = startOnMain { io(FakeDocuments()).pickForCreate("vault.csv", "text/csv", localOnly = true) }
        // Announced before the picker covers the main activity, so its
        // stop does not lock the session the export runs in.
        assertEquals(listOf("expect"), foreignActivities.calls)
        answer(activity, Activity.RESULT_OK, Intent().setData(document))

        assertEquals(document, picked.getCompleted())
        assertEquals(listOf("expect", "stop"), foreignActivities.calls)
    }

    @Test
    fun aResultDeliveredToARecreatedActivityStillReachesThePicker() {
        val first = Robolectric.buildActivity(FragmentActivity::class.java).setup()
        host.attach(first.get())
        val picked = startOnMain { io(FakeDocuments()).pickForCreate("vault.csv", "text/csv", localOnly = true) }
        val launched = shadowOf(first.get()).nextStartedActivityForResult

        // The activity is recreated while the picker is open; the result
        // goes to the new activity's registry.
        val state = Bundle()
        first.saveInstanceState(state).pause().stop().destroy()
        host.detach(first.get())
        val second = Robolectric.buildActivity(FragmentActivity::class.java).create(state).start()
        host.attach(second.get())
        second.get().activityResultRegistry.dispatchResult(
            launched.requestCode,
            Activity.RESULT_OK,
            Intent().setData(document),
        )
        shadowOf(Looper.getMainLooper()).idle()

        assertEquals(document, picked.getCompleted())
        assertEquals(listOf("expect", "stop"), foreignActivities.calls)
    }

    @Test
    fun aPickerThatCannotStartEndsTheExpectation() {
        val activity = attachedActivity()
        shadowOf(activity.application).checkActivities(true)

        val picked = startOnMain { io(FakeDocuments()).pickForOpen(listOf("text/csv")) }

        assertTrue(picked.getCompletionExceptionOrNull() is DernFailure.Failed)
        assertEquals(listOf("expect", "stop"), foreignActivities.calls)
    }

    @Test
    fun aDocumentOneByteOverFiftyMegabytesIsRefusedWhateverItsProviderClaims() {
        // The resolver is never asked for OpenableColumns.SIZE: only the
        // bytes actually read count.
        val documents = FakeDocuments(content = { streamOf(DocumentIo.MAXIMUM_DOCUMENT_BYTES + 1L) })
        val activity = attachedActivity()

        val picked = startOnMain { io(documents).pickForOpen(listOf("text/csv")) }
        answer(activity, Activity.RESULT_OK, Intent().setData(document))

        val failure = picked.getCompletionExceptionOrNull()
        assertTrue("$failure", failure is DernFailure.Failed)
        assertEquals(SafDocumentIo.TOO_LARGE_TEXT, (failure as DernFailure).userMessage)
    }

    @Test
    fun theBoundedReadStopsAtTheCapAndAcceptsExactlyFiftyMegabytes() {
        try {
            readBounded(streamOf(DocumentIo.MAXIMUM_DOCUMENT_BYTES + 1L), DocumentIo.MAXIMUM_DOCUMENT_BYTES)
            fail("one byte over the cap")
        } catch (e: DernFailure.Failed) {
            assertEquals(SafDocumentIo.TOO_LARGE_TEXT, e.userMessage)
        }
        try {
            readBounded(streamOf(Long.MAX_VALUE), 1024)
            fail("an endless stream")
        } catch (_: DernFailure.Failed) {
        }
        val exact = readBounded(streamOf(DocumentIo.MAXIMUM_DOCUMENT_BYTES.toLong()), DocumentIo.MAXIMUM_DOCUMENT_BYTES)
        assertEquals(DocumentIo.MAXIMUM_DOCUMENT_BYTES, exact.size)
    }

    @Test
    fun aPickedDocumentIsReadWithItsNameAndNoPersistablePermission() {
        val documents = FakeDocuments(content = { "title,password\n".byteInputStream() })
        val activity = attachedActivity()

        val picked = startOnMain { io(documents).pickForOpen(listOf("text/csv", "application/json")) }
        val launched = answer(activity, Activity.RESULT_OK, Intent().setData(document))

        assertEquals(Intent.ACTION_OPEN_DOCUMENT, launched.action)
        assertTrue(launched.hasCategory(Intent.CATEGORY_OPENABLE))
        assertArrayEquals(arrayOf("text/csv", "application/json"), launched.getStringArrayExtra(Intent.EXTRA_MIME_TYPES))
        assertEquals(0, launched.flags and Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION)
        val read: BoundedBytes = picked.getCompleted()!!
        assertEquals("vault.csv", read.displayName)
        assertEquals("title,password\n", read.bytes.decodeToString())
        assertTrue(activity.contentResolver.persistedUriPermissions.isEmpty())
    }

    @Test
    fun aCancelledPickerReadsNothing() {
        val activity = attachedActivity()
        val picked = startOnMain { io(FakeDocuments()).pickForOpen(emptyList()) }
        answer(activity, Activity.RESULT_CANCELED, null)
        assertNull(picked.getCompleted())
    }

    @Test
    fun aPickerNeedsAnAttachedActivity() {
        val picked = startOnMain { io(FakeDocuments()).pickForOpen(emptyList()) }
        assertTrue(picked.getCompletionExceptionOrNull() is DernFailure.Failed)
    }

    @Test
    fun thePlaintextPickerAsksForLocalStorageAndTheBackupPickerDoesNot() {
        val plaintext = createDocumentIntent("dern-export.csv", "text/csv", localOnly = true)
        assertEquals(Intent.ACTION_CREATE_DOCUMENT, plaintext.action)
        assertTrue(plaintext.getBooleanExtra(Intent.EXTRA_LOCAL_ONLY, false))
        assertEquals("dern-export.csv", plaintext.getStringExtra(Intent.EXTRA_TITLE))
        assertEquals("text/csv", plaintext.type)

        val backup = createDocumentIntent("dern-20261215.dern-backup", "application/octet-stream", localOnly = false)
        assertFalse(backup.hasExtra(Intent.EXTRA_LOCAL_ONLY))
    }

    @Test
    fun aPlaintextExportPicksALocalDocumentAndWritesItTruncated() {
        val documents = FakeDocuments()
        val activity = attachedActivity()
        val lock = FakeLockController()

        val exported = startOnMain {
            io(documents).exportToDocument(lock, "dern-export.csv", "text/csv", DocumentContent.Plaintext) {
                "title,password\n".toByteArray()
            }
        }
        val launched = answer(activity, Activity.RESULT_OK, Intent().setData(document))

        assertEquals(Intent.ACTION_CREATE_DOCUMENT, launched.action)
        assertTrue(launched.getBooleanExtra(Intent.EXTRA_LOCAL_ONLY, false))
        assertEquals(document, exported.getCompleted())
        assertEquals(listOf("open:wt"), documents.calls)
        assertEquals("title,password\n", documents.written.toString())
    }

    @Test
    fun aWriteUsesTruncateMode() {
        val documents = FakeDocuments()
        runBlocking { io(documents).write(document, byteArrayOf(1, 2, 3)) }
        assertEquals(listOf("open:wt"), documents.calls)
        assertArrayEquals(byteArrayOf(1, 2, 3), documents.written.toByteArray())
    }

    @Test
    fun aFailedWriteDeletesTheCreatedDocument() {
        val documents = FakeDocuments(failWrites = true)
        val lock = FakeLockController()
        val picking = object : DocumentIo by io(documents) {
            override suspend fun pickForCreate(name: String, mimeType: String, localOnly: Boolean): Uri = document
        }
        try {
            runBlocking {
                picking.exportToDocument(lock, "dern.dern-backup", "application/octet-stream", DocumentContent.Encrypted) {
                    byteArrayOf(1, 2, 3)
                }
            }
            fail("the write failed")
        } catch (e: DernFailure.Failed) {
            assertEquals(SafDocumentIo.WRITE_FAILED_TEXT, e.userMessage)
        }
        assertEquals(listOf("open:wt", "delete"), documents.calls)
    }

    @Test
    fun aLockDuringTheWriteDeletesTheCreatedDocument() {
        val lock = FakeLockController()
        val documents = FakeDocuments(onWrite = { if (lock.lockEpoch.value == 0L) lock.lockNow(LockReason.OS_LOCKED) })
        val picking = object : DocumentIo by io(documents) {
            override suspend fun pickForCreate(name: String, mimeType: String, localOnly: Boolean): Uri = document
        }
        try {
            runBlocking {
                picking.exportToDocument(lock, "dern-export.csv", "text/csv", DocumentContent.Plaintext) { byteArrayOf(1) }
            }
            fail("the write was interrupted by a lock")
        } catch (_: DernFailure.Locked) {
        }
        assertEquals(listOf("open:wt", "delete"), documents.calls)
    }

    @Test
    fun aDocumentTheProviderCannotDeleteIsEmptied() {
        val documents = FakeDocuments(deletable = false)
        runBlocking {
            io(documents).write(document, byteArrayOf(1, 2, 3))
            io(documents).delete(document)
        }
        assertEquals(listOf("open:wt", "delete", "open:wt"), documents.calls)
        assertEquals(0, documents.written.size())
    }
}
