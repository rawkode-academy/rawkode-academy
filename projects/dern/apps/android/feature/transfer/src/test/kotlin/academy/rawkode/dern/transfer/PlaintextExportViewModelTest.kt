package academy.rawkode.dern.transfer

import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.data.ReauthenticationScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.time.LocalDate

/**
 * The plaintext export (S10, S11, S20): re-authentication and the risk
 * acknowledgement are both required, the destination is picked before the
 * re-authentication, the body goes to the file and nowhere else, a lock or
 * a failure deletes the picked document, and failures are shown.
 */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(manifest = Config.NONE)
class PlaintextExportViewModelTest {
    private val harness = TransferHarness()
    private lateinit var viewModel: PlaintextExportViewModel

    @Before
    fun setUp() {
        Dispatchers.setMain(UnconfinedTestDispatcher())
        viewModel = PlaintextExportViewModel(harness.dependencies) { LocalDate.of(2026, 12, 15) }
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun answerPrompt() {
        val prompt = viewModel.prompt.value as TransferPrompt.Reauthenticate
        viewModel.answerPrompt(if (prompt.passphraseRequired) secret("current passphrase") else null)
    }

    @Test
    fun exactCsvIsOffByDefaultAndTheExportAsksForSpreadsheetSafeCsv() {
        assertFalse(PlaintextExportUiState().exactCsv)
        assertFalse(viewModel.state.value.exactCsv)

        viewModel.requestExport()
        viewModel.export(acknowledgedRisk = true)
        answerPrompt()

        assertEquals(false, harness.operations.exactCsvSeen)
        assertEquals("csv", harness.operations.formatSeen)
    }

    @Test
    fun exactCsvIsPassedOnlyWhenTurnedOnAndNeverForJson() {
        viewModel.setExactCsv(true)
        viewModel.export(acknowledgedRisk = true)
        answerPrompt()
        assertEquals(true, harness.operations.exactCsvSeen)

        viewModel.selectFormat(PlaintextFormat.Json)
        viewModel.export(acknowledgedRisk = true)
        answerPrompt()
        assertEquals("json", harness.operations.formatSeen)
        assertEquals(false, harness.operations.exactCsvSeen)
    }

    @Test
    fun nothingIsPickedOrExportedWithoutTheRiskAcknowledgement() {
        viewModel.requestExport()
        assertTrue(viewModel.state.value.acknowledging)

        viewModel.export(acknowledgedRisk = false)

        assertFalse(viewModel.state.value.acknowledging)
        assertEquals(emptyList<String>(), harness.steps.all)
    }

    @Test
    fun theDestinationIsPickedBeforeReauthenticationAndTheBodyGoesOnlyToTheFile() {
        harness.reauthenticator.method = ReauthenticationMethod.Passphrase
        viewModel.requestExport()
        viewModel.export(acknowledgedRisk = true)

        // The picker ran first; the export now waits on re-authentication.
        assertEquals(listOf("pick", "method"), harness.steps.all)
        assertEquals(TransferPrompt.Reauthenticate(ReauthenticationScope.ExportPlaintext, true), viewModel.prompt.value)
        val (name, mimeType, localOnly) = harness.documents.created!!
        assertEquals("dern-export-20261215.csv", name)
        assertEquals("text/csv", mimeType)
        assertTrue("a plaintext export asks for local storage", localOnly)

        answerPrompt()

        assertEquals(listOf("pick", "method", "reauthenticate", "plaintext", "write"), harness.steps.all)
        assertEquals("current passphrase", harness.reauthenticator.passphraseSeen)
        assertEquals(true, harness.reauthenticator.acknowledgedRiskSeen)
        assertEquals(ReauthenticationScope.ExportPlaintext, harness.reauthenticator.scopeSeen)
        assertArrayEquals(harness.operations.plaintextBody.toByteArray(), harness.documents.written)
        // The written buffer was zeroed and the record dropped its contents.
        assertTrue(harness.documents.writtenArray!!.all { it == 0.toByte() })
        assertEquals("", harness.operations.lastPlaintextResult!!.contents)
        val state = viewModel.state.value
        assertTrue(state.saved)
        assertFalse(state.busy)
        assertNull(viewModel.prompt.value)
        assertFalse("the body never reaches the screen state", state.toString().contains("correct-horse"))
    }

    @Test
    fun aLockBetweenPickingAndWritingDeletesTheEmptyDocument() {
        viewModel.export(acknowledgedRisk = true)
        assertEquals(listOf("pick", "method"), harness.steps.all)

        harness.lock.lock()

        assertEquals(listOf("pick", "method", "delete"), harness.steps.all)
        assertNull(viewModel.prompt.value)
        assertEquals(PlaintextExportUiState(), viewModel.state.value)
        assertNull(harness.documents.written)
    }

    @Test
    fun aLockWhileRustExportsDeletesTheDocumentAndWritesNothing() {
        harness.operations.onCall = { harness.lock.lock() }
        viewModel.export(acknowledgedRisk = true)
        answerPrompt()

        assertEquals(listOf("pick", "method", "reauthenticate", "plaintext", "delete"), harness.steps.all)
        assertNull(harness.documents.written)
        assertFalse(viewModel.state.value.saved)
    }

    @Test
    fun aFailedExportShowsItsErrorAndDeletesTheDocument() {
        harness.operations.failure = DernFailure.Failed("Re-authentication failed.")
        viewModel.export(acknowledgedRisk = true)
        answerPrompt()

        assertEquals("Re-authentication failed.", viewModel.state.value.errorMessage)
        assertFalse(viewModel.state.value.busy)
        assertTrue(harness.documents.deleted)

        viewModel.dismissError()
        assertNull(viewModel.state.value.errorMessage)
    }

    @Test
    fun anUnexpectedFailureShowsAGenericTextNeverItsMessage() {
        harness.operations.failure = IllegalStateException("row 3: correct-horse-battery")
        viewModel.export(acknowledgedRisk = true)
        answerPrompt()

        assertEquals(GENERIC_FAILURE_TEXT, viewModel.state.value.errorMessage)
        assertTrue(harness.documents.deleted)
    }

    @Test
    fun cancellingReauthenticationDeletesTheDocumentQuietly() {
        viewModel.export(acknowledgedRisk = true)
        viewModel.dismissPrompt()

        assertEquals(listOf("pick", "method", "delete"), harness.steps.all)
        assertNull(viewModel.state.value.errorMessage)
        assertFalse(viewModel.state.value.busy)
    }

    @Test
    fun aCancelledPickerExportsNothing() {
        harness.documents.pickedForCreate = null
        viewModel.export(acknowledgedRisk = true)

        assertEquals(listOf("pick"), harness.steps.all)
        assertFalse(viewModel.state.value.saved)
        assertFalse(viewModel.state.value.busy)
    }

    @Test
    fun aPassphraseAnsweredAfterTheExportEndedIsWiped() {
        val late = secret("too late")
        viewModel.answerPrompt(late)
        assertTrue(late.isWiped)
    }
}
