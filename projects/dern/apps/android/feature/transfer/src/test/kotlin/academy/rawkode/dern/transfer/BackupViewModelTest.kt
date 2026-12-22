package academy.rawkode.dern.transfer

import academy.rawkode.dern.core.ImportDuplicatePolicy
import academy.rawkode.dern.data.BoundedBytes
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
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.time.LocalDate
import java.time.ZoneOffset

/**
 * The encrypted backup: saved to a file picked before re-authentication,
 * its bytes written and then dropped, and restored from a file after its
 * header was read.
 */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(manifest = Config.NONE)
class BackupViewModelTest {
    private val harness = TransferHarness()
    private lateinit var viewModel: BackupViewModel

    @Before
    fun setUp() {
        Dispatchers.setMain(UnconfinedTestDispatcher())
        viewModel = BackupViewModel(harness.dependencies, { LocalDate.of(2026, 12, 15) }, { ZoneOffset.UTC })
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    /** Every byte array the view model holds in a field. */
    private fun heldByteArrays(): List<ByteArray> =
        BackupViewModel::class.java.declaredFields
            .filter { it.type == ByteArray::class.java }
            .mapNotNull { field ->
                field.isAccessible = true
                field.get(viewModel) as ByteArray?
            }

    @Test
    fun aBackupIsWrittenToThePickedFileAndNotKeptAfterwards() {
        val password = secret("backup password")
        val confirmation = secret("backup password")
        viewModel.createBackup(password, confirmation)

        // The destination is picked before re-authentication.
        assertEquals(listOf("pick", "method"), harness.steps.all)
        val (name, mimeType, localOnly) = harness.documents.created!!
        assertEquals("dern-20261215.dern-backup", name)
        assertEquals("application/octet-stream", mimeType)
        assertFalse("an encrypted backup may go to any provider", localOnly)
        assertEquals(TransferPrompt.Reauthenticate(ReauthenticationScope.ExportBackup, false), viewModel.prompt.value)

        viewModel.answerPrompt(null)

        assertEquals(listOf("pick", "method", "reauthenticate", "backup", "inspect", "write"), harness.steps.all)
        assertEquals(false, harness.reauthenticator.acknowledgedRiskSeen)
        assertEquals("backup password", harness.operations.backupPasswordSeen)
        assertArrayEquals(harness.operations.backupBytes, harness.documents.written)
        assertTrue("the written bytes were zeroed", harness.documents.writtenArray!!.all { it == 0.toByte() })
        assertEquals(emptyList<ByteArray>(), heldByteArrays())
        assertTrue(password.isWiped)
        assertTrue(confirmation.isWiped)
        val saved = viewModel.state.value.saved
        assertNotNull(saved)
        assertEquals("did:plc:example", saved!!.accountDid)
        assertFalse(viewModel.state.value.creating)
    }

    @Test
    fun aBackupThatMayBeMissingItemsSaysSo() {
        harness.operations.backupWarnings = listOf("Personal: item x is missing from this copy of the vault")
        viewModel.createBackup(secret("backup password"), secret("backup password"))
        viewModel.answerPrompt(null)

        assertNotNull(viewModel.state.value.saved)
        assertEquals(harness.operations.backupWarnings, viewModel.state.value.savedWarnings)
    }

    @Test
    fun aPassphraseUserTypesTheirPassphraseAfterPicking() {
        harness.reauthenticator.method = ReauthenticationMethod.Passphrase
        viewModel.createBackup(secret("backup password"), secret("backup password"))
        assertEquals(TransferPrompt.Reauthenticate(ReauthenticationScope.ExportBackup, true), viewModel.prompt.value)

        viewModel.answerPrompt(secret("current passphrase"))

        assertEquals("current passphrase", harness.reauthenticator.passphraseSeen)
        assertNotNull(viewModel.state.value.saved)
    }

    @Test
    fun aShortOrMismatchedPasswordPicksNothingAndIsWiped() {
        val short = secret("short")
        val again = secret("short")
        viewModel.createBackup(short, again)
        assertEquals(SHORT_BACKUP_PASSWORD_TEXT, viewModel.state.value.errorMessage)
        assertTrue(short.isWiped && again.isWiped)

        val password = secret("backup password")
        val other = secret("another password")
        viewModel.createBackup(password, other)
        assertEquals(BACKUP_PASSWORD_MISMATCH_TEXT, viewModel.state.value.errorMessage)
        assertTrue(password.isWiped && other.isWiped)

        assertEquals(emptyList<String>(), harness.steps.all)
    }

    @Test
    fun aLockBetweenPickingAndWritingDeletesTheEmptyDocument() {
        val password = secret("backup password")
        viewModel.createBackup(password, secret("backup password"))

        harness.lock.lock()

        assertEquals(listOf("pick", "method", "delete"), harness.steps.all)
        assertNull(viewModel.prompt.value)
        assertTrue(password.isWiped)
        assertEquals(BackupUiState(), viewModel.state.value)
    }

    @Test
    fun aLockWhileRustSealsTheBackupDeletesTheDocument() {
        harness.operations.onCall = { if (it == "backup") harness.lock.lock() }
        viewModel.createBackup(secret("backup password"), secret("backup password"))
        viewModel.answerPrompt(null)

        assertTrue(harness.documents.deleted)
        assertNull(harness.documents.written)
        assertNull(viewModel.state.value.saved)
    }

    @Test
    fun aFailedBackupShowsItsErrorAndDeletesTheDocument() {
        harness.operations.failure = DernFailure.Failed("Re-authentication failed.")
        viewModel.createBackup(secret("backup password"), secret("backup password"))
        viewModel.answerPrompt(null)

        assertEquals("Re-authentication failed.", viewModel.state.value.errorMessage)
        assertTrue(harness.documents.deleted)
        assertFalse(viewModel.state.value.creating)
    }

    @Test
    fun aBackupIsRestoredFromAFileAfterItsHeaderIsShown() {
        val file = byteArrayOf(1, 2, 3, 4)
        harness.documents.opened = BoundedBytes("dern-20261201.dern-backup", file)
        viewModel.chooseBackupFile()

        val selection = viewModel.state.value.selection!!
        assertEquals("dern-20261201.dern-backup", selection.displayName)
        assertEquals("did:plc:example", selection.header.accountDid)
        assertTrue(viewModel.state.value.canRestore)

        viewModel.selectDuplicatePolicy(ImportDuplicatePolicy.MERGE)
        val password = secret("backup password")
        viewModel.restore(password)

        assertEquals(listOf("open", "inspect", "restore"), harness.steps.all)
        assertArrayEquals(byteArrayOf(1, 2, 3, 4), harness.operations.restoreBytesSeen)
        assertEquals("backup password", harness.operations.backupPasswordSeen)
        assertEquals(ImportDuplicatePolicy.MERGE, harness.operations.policySeen)
        assertTrue(password.isWiped)
        assertTrue("the restored file's bytes were zeroed", file.all { it == 0.toByte() })
        assertFalse(viewModel.holdsRestoreBytes)
        assertNull(viewModel.state.value.selection)
        assertEquals(2, viewModel.state.value.restored!!.writtenItems)
    }

    @Test
    fun aWrongPasswordKeepsTheFileForAnotherTry() {
        harness.documents.opened = BoundedBytes("backup", byteArrayOf(1, 2, 3))
        viewModel.chooseBackupFile()
        harness.operations.failure = DernFailure.ImportFailed(null)

        viewModel.restore(secret("wrong password"))

        assertEquals(DernFailure.ImportFailed(null).userMessage, viewModel.state.value.errorMessage)
        assertTrue(viewModel.holdsRestoreBytes)
        assertNotNull(viewModel.state.value.selection)
    }

    @Test
    fun aFileThatIsNotABackupIsRefusedAndDropped() {
        val file = byteArrayOf(7, 7, 7)
        harness.documents.opened = BoundedBytes("notes.txt", file)
        harness.operations.failure = DernFailure.ImportFailed(null)

        viewModel.chooseBackupFile()

        assertNotNull(viewModel.state.value.errorMessage)
        assertNull(viewModel.state.value.selection)
        assertFalse(viewModel.holdsRestoreBytes)
        assertTrue(file.all { it == 0.toByte() })
    }

    @Test
    fun aFileOverTheCapIsRefusedWithTheReadersError() {
        harness.documents.openFailure = DernFailure.Failed("This file is larger than 50 MB.")

        viewModel.chooseBackupFile()

        assertEquals("This file is larger than 50 MB.", viewModel.state.value.errorMessage)
        assertNull(viewModel.state.value.selection)
    }

    @Test
    fun aLockDropsTheChosenBackup() {
        val file = byteArrayOf(1, 2, 3)
        harness.documents.opened = BoundedBytes("backup", file)
        viewModel.chooseBackupFile()

        harness.lock.lock()

        assertFalse(viewModel.holdsRestoreBytes)
        assertTrue(file.all { it == 0.toByte() })
        assertEquals(BackupUiState(), viewModel.state.value)
    }

    @Test
    fun anEmptyRestorePasswordIsRefusedBeforeRust() {
        harness.documents.opened = BoundedBytes("backup", byteArrayOf(1))
        viewModel.chooseBackupFile()

        viewModel.restore(secret(""))

        assertEquals(EMPTY_BACKUP_PASSWORD_TEXT, viewModel.state.value.errorMessage)
        assertEquals(listOf("open", "inspect"), harness.steps.all)
    }
}
