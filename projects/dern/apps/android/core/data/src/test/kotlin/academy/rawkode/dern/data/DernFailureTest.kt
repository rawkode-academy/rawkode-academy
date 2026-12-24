package academy.rawkode.dern.data

import academy.rawkode.dern.PasskeyOperationException
import academy.rawkode.dern.core.DernException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

/** Errors reach the UI as [DernFailure], with user-safe text. */
class DernFailureTest {
    /** A parse error that quotes its input, as a CSV or JSON parser may. */
    private val quotingError = "CSV parse error at record 7: unexpected \"hunter2-secret\" after the password"

    @Test
    fun rustsLockedErrorBecomesLocked() {
        assertTrue(DernException.Failed("Dern is locked").toFailure(ErrorRedaction.None) is DernFailure.Locked)
    }

    @Test
    fun anExpiredSessionKeepsRustsText() {
        val failure = DernException.SessionExpired("Your sign-in session expired. Sign in again to sync.")
            .toFailure(ErrorRedaction.None)
        assertTrue(failure is DernFailure.SessionExpired)
        assertEquals("Your sign-in session expired. Sign in again to sync.", failure.userMessage)
    }

    @Test
    fun rustsMessageIsShownOnOneLineAndCapped() {
        val failure = DernException.Failed("first line\nsecond ${"x".repeat(500)}").toFailure(ErrorRedaction.None)
        assertTrue(failure is DernFailure.Failed)
        assertFalse(failure.userMessage.contains('\n'))
        assertEquals(DernFailure.MAXIMUM_MESSAGE_LENGTH, failure.userMessage.length)
    }

    @Test
    fun aServerThatCannotBeReachedIsSaidInPlainWords() {
        val failure = DernException.Failed(
            "network error: com.atproto.space.listSpaces: error sending request for url (https://pds.example/xrpc)",
        ).toFailure(ErrorRedaction.None)
        assertTrue(failure is DernFailure.Unreachable)
        assertFalse(failure.userMessage.contains("https://"))

        val refused = DernException.Failed("rollback detected for vault").toFailure(ErrorRedaction.None)
        assertEquals("rollback detected for vault", refused.userMessage)
    }

    @Test
    fun otherExceptionsNeverShowTheirText() {
        val failure = IllegalStateException("token=abc123").toFailure(ErrorRedaction.None)
        assertTrue(failure is DernFailure.Failed)
        assertFalse(failure.userMessage.contains("abc123"))
    }

    @Test
    fun aPasskeyPromptFailureShowsItsUserText() {
        val failure = PasskeyOperationException("The passkey prompt was cancelled.").toFailure(ErrorRedaction.None)
        assertEquals("The passkey prompt was cancelled.", failure.userMessage)
    }

    @Test
    fun anImportErrorKeepsOnlyTheRecordNumber() {
        val failure = DernException.Failed(quotingError).toFailure(ErrorRedaction.Import)
        assertTrue(failure is DernFailure.ImportFailed)
        assertEquals(7, (failure as DernFailure.ImportFailed).recordNumber)
        assertSafe(failure)
    }

    @Test
    fun anImportErrorWithoutARecordNumberIsTheFixedText() {
        val failure = DernException.Failed("invalid JSON near \"hunter2-secret\"").toFailure(ErrorRedaction.Import)
        assertNull((failure as DernFailure.ImportFailed).recordNumber)
        assertEquals(DernFailure.IMPORT_TEXT, failure.userMessage)
    }

    @Test
    fun noImportMethodSurfacesItsInputText() {
        val importCalls = listOf(
            "previewImport", "applyImport", "restoreDernBackup", "importPasskeysCxf", "inspectDernBackup",
            "receivePasskeys",
        )
        val throwing = importCalls.associateWith { { _: Array<out Any?> -> throw DernException.Failed(quotingError) } }
        val methods = repositoryMethods().filter { it.kotlinName in importCalls }
        assertEquals(importCalls.sorted(), methods.map { it.kotlinName }.sorted())
        for (method in methods) {
            val fakes = Fakes(clientBehaviour = throwing, functionBehaviour = throwing)
            val repository = fakes.repository(Dispatchers.Unconfined)
            try {
                runBlocking { invokeRepository(method, repository, argumentsFor(method)) }
                fail("${method.kotlinName} should fail")
            } catch (failure: DernFailure) {
                assertTrue(method.kotlinName, failure is DernFailure.ImportFailed)
                assertSafe(failure)
            }
        }
    }

    @Test
    fun theSameErrorOutsideAnImportShowsRustsText() {
        val fakes = Fakes(clientBehaviour = mapOf("items" to { _ -> throw DernException.Failed("vault not found") }))
        val repository = fakes.repository(Dispatchers.Unconfined)
        try {
            runBlocking { repository.items("vault") }
            fail("expected a failure")
        } catch (failure: DernFailure.Failed) {
            assertEquals("vault not found", failure.userMessage)
        }
    }

    private fun assertSafe(failure: DernFailure) {
        for (text in listOf(failure.userMessage, failure.message.orEmpty(), failure.toString())) {
            assertFalse(text, text.contains("hunter2"))
            assertFalse(text, text.contains("unexpected"))
        }
        assertNull("the Rust error must not ride along as the cause", failure.cause)
    }
}
