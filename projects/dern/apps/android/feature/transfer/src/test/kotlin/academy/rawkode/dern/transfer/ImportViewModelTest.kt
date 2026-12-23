package academy.rawkode.dern.transfer

import academy.rawkode.dern.core.ImportDestinationChoice
import academy.rawkode.dern.core.ImportDuplicatePolicy
import academy.rawkode.dern.core.ImportSourceFormat
import academy.rawkode.dern.data.BoundedBytes
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.DocumentIo
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * The import: a bounded file or pasted text, a detected and changeable
 * format, a dry run before anything is written, and the data dropped once
 * it is no longer needed.
 */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(manifest = Config.NONE)
class ImportViewModelTest {
    private val harness = TransferHarness()
    private lateinit var viewModel: ImportViewModel
    private val csv = "name,url,username,password\nMail,https://mail.example,me,hunter22\n".toByteArray()

    @Before
    fun setUp() {
        Dispatchers.setMain(UnconfinedTestDispatcher())
        viewModel = ImportViewModel(harness.dependencies)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    @Test
    fun warningsThatAreNotListedAreCounted() {
        assertEquals(listOf("one", "two"), shownWarnings(listOf("one", "two")))
        val shown = shownWarnings(List(SHOWN_WARNINGS + 3) { "warning $it" })
        assertEquals(SHOWN_WARNINGS + 1, shown.size)
        assertEquals("And 3 more, not listed here.", shown.last())
    }

    @Test
    fun aPickedFileIsDetectedPreviewedAndOnlyThenApplied() {
        val file = csv.copyOf()
        harness.documents.opened = BoundedBytes("passwords.csv", file)
        viewModel.chooseFile()

        val picked = viewModel.state.value
        assertEquals(ImportSelection("passwords.csv", csv.size, fromFile = true), picked.selection)
        assertEquals(ImportSourceFormat.BROWSER_AUTO_CSV, picked.format)
        assertEquals(DEFAULT_DUPLICATE_POLICY, picked.duplicatePolicy)
        assertFalse("no import before a dry run", picked.canApply)
        viewModel.apply(null)
        assertEquals(listOf("open"), harness.steps.all)

        viewModel.preview(null)
        val previewed = viewModel.state.value.preview!!
        assertEquals(2, previewed.totalItems)
        assertEquals(1, previewed.conflictCount)
        assertTrue("a long warning is capped", previewed.warnings.single().length <= 200)
        assertTrue(viewModel.state.value.canApply)

        viewModel.selectDuplicatePolicy(ImportDuplicatePolicy.SKIP)
        viewModel.apply(null)

        assertEquals(listOf("open", "preview", "apply"), harness.steps.all)
        assertArrayEquals(csv, harness.operations.dataSeen)
        assertEquals(ImportDuplicatePolicy.SKIP, harness.operations.policySeen)
        val done = viewModel.state.value
        assertEquals(2, done.result!!.writtenItems)
        assertNull(done.selection)
        assertNull(done.preview)
        assertTrue("an unencrypted source file should be deleted", done.suggestDeletingSource)
        assertFalse(viewModel.holdsData)
        assertTrue("the imported bytes were zeroed", file.all { it == 0.toByte() })
    }

    @Test
    fun anExportIsImportedOnlyOnceEveryVaultInItHasADestination() {
        harness.operations.asksDestination = true
        harness.documents.opened = BoundedBytes("export.csv", csv.copyOf())
        viewModel.chooseFile()
        viewModel.preview(null)
        val preview = viewModel.state.value.preview!!
        assertEquals(listOf("A new vault", "Home"), preview.targets.map { it.name })
        assertFalse(viewModel.state.value.canApply)

        viewModel.chooseDestination("Private", NEW_VAULT_TARGET, null)
        assertFalse("Work has nowhere to go yet", viewModel.state.value.canApply)
        viewModel.apply(null)
        assertEquals(listOf("open", "preview"), harness.steps.all)

        viewModel.chooseDestination("Work", preview.targets.last(), null)
        val choices = listOf(
            ImportDestinationChoice("Private", null),
            ImportDestinationChoice("Work", "at:space/did:plc:me/vault/home"),
        )
        assertEquals("the dry run runs again", choices, harness.operations.previewDestinationsSeen)
        assertTrue(viewModel.state.value.canApply)
        viewModel.apply(null)
        assertEquals(choices, harness.operations.applyDestinationsSeen)
        assertTrue(viewModel.state.value.destinations.isEmpty())
    }

    @Test
    fun anEncryptedFileAsksForItsPasswordWhichIsWipedAfterUse() {
        val kdbx = byteArrayOf(0x03, 0xD9.toByte(), 0xA2.toByte(), 0x9A.toByte(), 0x67, 0xFB.toByte(), 0x4B, 0xB5.toByte(), 1)
        harness.documents.opened = BoundedBytes("vault.kdbx", kdbx)
        harness.operations.plaintextSource = false
        viewModel.chooseFile()
        assertEquals(ImportSourceFormat.KEE_PASS_KDBX, viewModel.state.value.format)
        assertTrue(viewModel.state.value.needsPassword)

        val password = secret("database password")
        viewModel.preview(password)
        assertEquals("database password", harness.operations.previewPasswordSeen)
        assertTrue(password.isWiped)

        val again = secret("database password")
        viewModel.apply(again)
        assertEquals("database password", harness.operations.applyPasswordSeen)
        assertTrue(again.isWiped)
        assertFalse("an encrypted source needs no clean-up", viewModel.state.value.suggestDeletingSource)
    }

    @Test
    fun aPasswordIsNotSentForAFormatThatHasNone() {
        harness.documents.opened = BoundedBytes("passwords.csv", csv.copyOf())
        viewModel.chooseFile()
        val password = secret("left over")

        viewModel.preview(password)

        assertNull(harness.operations.previewPasswordSeen)
        assertTrue(password.isWiped)
    }

    @Test
    fun aFileOverFiftyMegabytesIsRefusedWithTheReadersError() {
        harness.documents.openFailure = DernFailure.Failed("This file is larger than 64 MB.")

        viewModel.chooseFile()

        assertEquals("This file is larger than 64 MB.", viewModel.state.value.errorMessage)
        assertNull(viewModel.state.value.selection)
        assertFalse(viewModel.holdsData)
    }

    @Test
    fun pastedTextIsUsedWithoutAStringAndItsCharactersAreWiped() {
        val pasted = secret("API_KEY=abc123\nDATABASE_URL=postgres://x\n")
        viewModel.usePastedText(pasted)

        assertTrue(pasted.isWiped)
        val state = viewModel.state.value
        assertEquals(PASTED_DATA_NAME, state.selection!!.displayName)
        assertFalse(state.selection!!.fromFile)
        assertEquals(ImportSourceFormat.DOT_ENV, state.format)

        viewModel.preview(null)
        viewModel.apply(null)
        assertArrayEquals("API_KEY=abc123\nDATABASE_URL=postgres://x\n".toByteArray(), harness.operations.dataSeen)
        assertFalse("pasted text leaves no file behind", viewModel.state.value.suggestDeletingSource)
    }

    @Test
    fun changingTheFormatNeedsANewDryRun() {
        harness.documents.opened = BoundedBytes("passwords.csv", csv.copyOf())
        viewModel.chooseFile()
        viewModel.preview(null)
        assertNotNull(viewModel.state.value.preview)

        viewModel.selectFormat(ImportSourceFormat.CHROME_CSV)

        assertNull(viewModel.state.value.preview)
        assertFalse(viewModel.state.value.canApply)
        viewModel.preview(null)
        assertEquals(ImportSourceFormat.CHROME_CSV, harness.operations.formatSeenForImport)
    }

    @Test
    fun aFailedImportShowsTheRedactedError() {
        harness.documents.opened = BoundedBytes("passwords.csv", csv.copyOf())
        viewModel.chooseFile()
        harness.operations.failure = DernFailure.ImportFailed(3)

        viewModel.preview(null)

        assertEquals(DernFailure.ImportFailed(3).userMessage, viewModel.state.value.errorMessage)
        assertFalse(viewModel.state.value.busy)
        assertTrue("the data stays for another try", viewModel.holdsData)
    }

    @Test
    fun aLockDropsTheDataAndTheScreenState() {
        val file = csv.copyOf()
        harness.documents.opened = BoundedBytes("passwords.csv", file)
        viewModel.chooseFile()
        viewModel.preview(null)

        harness.lock.lock()

        assertFalse(viewModel.holdsData)
        assertTrue(file.all { it == 0.toByte() })
        assertEquals(ImportUiState(), viewModel.state.value)
    }

    @Test
    fun clearingTheSelectionZeroesTheData() {
        val file = csv.copyOf()
        harness.documents.opened = BoundedBytes("passwords.csv", file)
        viewModel.chooseFile()

        viewModel.clearSelection()

        assertNull(viewModel.state.value.selection)
        assertTrue(file.all { it == 0.toByte() })
    }

    @Test
    fun oversizedPastedTextIsRefusedAndWiped() {
        val raw = CharArray(DocumentIo.MAXIMUM_DOCUMENT_BYTES + 1) { 'a' }
        val pasted = SecretInput.adopt(raw)

        viewModel.usePastedText(pasted)

        assertTrue(pasted.isWiped)
        assertTrue(raw.all { it == '\u0000' })
        assertFalse(viewModel.holdsData)
        assertNull(viewModel.state.value.selection)
        assertNotNull(viewModel.state.value.errorMessage)
    }
}
