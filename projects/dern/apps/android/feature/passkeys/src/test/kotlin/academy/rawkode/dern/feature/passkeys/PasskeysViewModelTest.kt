package academy.rawkode.dern.feature.passkeys

import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.ReauthScope
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.security.SecretInput
import android.os.Looper
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import java.lang.reflect.Modifier

/**
 * The Passkeys ViewModel over the real service and repository: no step of
 * the delete or export flow can be skipped, and a CXF export never reaches
 * the ViewModel's state or fields.
 */
@RunWith(RobolectricTestRunner::class)
@Config(manifest = Config.NONE)
class PasskeysViewModelTest {
    private val harness = PasskeysHarness()
    private val client = harness.client
    private val owner = object : ViewModelStoreOwner {
        override val viewModelStore = ViewModelStore()
    }

    @After
    fun clearStore() = owner.viewModelStore.clear()

    private fun viewModel(): PasskeysViewModel {
        val model = ViewModelProvider.create(
            owner,
            viewModelFactory { initializer { PasskeysViewModel(harness.service) } },
        )[PasskeysViewModel::class]
        settle(model)
        return model
    }

    /** Runs the main looper until the repository's background calls finished. */
    private fun settle(model: PasskeysViewModel, until: (PasskeysUiState) -> Boolean = { !it.busy && !it.loading }) {
        repeat(500) {
            shadowOf(Looper.getMainLooper()).idle()
            if (until(model.state.value)) return
            Thread.sleep(5)
        }
        throw AssertionError("the state never settled: ${model.state.value}")
    }

    private fun passphrase(text: String = CORRECT_PASSPHRASE) = SecretInput.adopt(text.toCharArray())

    @Test
    fun loadsThePasskeysAndTheWritableVaults() {
        val model = viewModel()
        val state = model.state.value
        assertEquals(listOf("a.example", "example.com"), state.passkeys.map { it.rpId })
        assertEquals(listOf("Personal", "Team"), state.vaults.map { it.name })
        assertNull(state.loadError)
    }

    // ── Export ──────────────────────────────────────────────────────────────

    @Test
    fun anExportWithoutTheBoxTickedGoesNoFurther() {
        val model = viewModel()
        model.startExport()
        assertEquals(PasskeysDialog.ExportRisk, model.state.value.dialog)

        model.acknowledgeExportRisk(false)
        settle(model)
        assertEquals("the risk dialog stays", PasskeysDialog.ExportRisk, model.state.value.dialog)

        // Skipping straight to the export from the risk dialog is refused.
        val secret = passphrase()
        model.export(secret)
        settle(model)
        assertTrue(secret.isWiped)
        assertEquals(PasskeysDialog.ExportRisk, model.state.value.dialog)
        assertTrue("no picker opened", harness.documents.steps.isEmpty())
        assertFalse("beginReauth" in client.calls)
        assertFalse("exportPasskeysCxfWithReauth" in client.calls)
    }

    @Test
    fun anExportRunsOnlyAfterTheBoxAndTheReauthenticationAndNeverReachesTheViewModel() {
        val model = viewModel()
        model.startExport()
        model.acknowledgeExportRisk(true)
        settle(model)
        assertEquals(
            PasskeysDialog.ReauthenticateExport(passphraseRequired = true, acknowledgedRisk = true),
            model.state.value.dialog,
        )

        model.export(passphrase())
        settle(model)

        assertNull(model.state.value.dialog)
        assertTrue(model.state.value.message!!.startsWith("Passkeys exported"))
        assertEquals(listOf(ReauthScope.EXPORT to true), client.beginScopes)
        assertEquals(CXF_BODY, harness.documents.written!!.decodeToString())
        assertNoCxfIn(model)
    }

    @Test
    fun aWrongPassphraseKeepsTheExportDialogWithTheErrorAndWritesNothing() {
        val model = viewModel()
        model.startExport()
        model.acknowledgeExportRisk(true)
        settle(model)

        model.export(passphrase("wrong"))
        settle(model)

        val dialog = model.state.value.dialog as PasskeysDialog.ReauthenticateExport
        assertEquals("wrong passphrase", dialog.error)
        assertNull(harness.documents.written)
        assertEquals("delete", harness.documents.steps.last())
    }

    @Test
    fun aLockDuringTheExportClosesTheDialog() {
        val model = viewModel()
        model.startExport()
        model.acknowledgeExportRisk(true)
        settle(model)
        harness.documents.duringPick = { harness.lock.lockNow(LockReason.EXPLICIT) }

        model.export(passphrase())
        settle(model)

        assertNull(model.state.value.dialog)
        assertEquals("Dern is locked.", model.state.value.message)
        assertNull(harness.documents.written)
    }

    // ── Delete ──────────────────────────────────────────────────────────────

    @Test
    fun aDeletionNeedsTheConfirmationAndThenTheReauthentication() {
        val model = viewModel()
        val target = model.state.value.passkeys.first()
        model.startDelete(target)
        assertEquals(PasskeysDialog.ConfirmDelete(target), model.state.value.dialog)

        // Deleting straight from the confirmation is refused.
        val early = passphrase()
        model.delete(early)
        settle(model)
        assertTrue(early.isWiped)
        assertFalse("deletePasskeyWithReauth" in client.calls)

        model.confirmDelete()
        settle(model)
        assertEquals(
            PasskeysDialog.ReauthenticateDelete(target, passphraseRequired = true),
            model.state.value.dialog,
        )

        model.delete(passphrase())
        settle(model)
        assertNull(model.state.value.dialog)
        assertEquals("Passkey deleted.", model.state.value.message)
        assertEquals(ReauthScope.DELETE_PASSKEY, client.deleteTicket!!.scope)
        assertTrue(harness.hooks.contains("clearLoginIndex after deletePasskeyWithReauth"))
        assertEquals("the list is reloaded", "listPasskeys", client.calls.filter { it == "listPasskeys" }.let { it.last() })
    }

    @Test
    fun aDeviceKeyUserGetsNoPassphraseField() {
        client.unlockMethod = UnlockMethod.DEVICE_KEY
        val model = viewModel()
        model.startDelete(model.state.value.passkeys.first())
        model.confirmDelete()
        settle(model)

        val dialog = model.state.value.dialog as PasskeysDialog.ReauthenticateDelete
        assertFalse(dialog.passphraseRequired)
    }

    @Test
    fun aFailedDeletionStaysInTheDialogWithRustsMessage() {
        val model = viewModel()
        model.startDelete(model.state.value.passkeys.first())
        model.confirmDelete()
        settle(model)

        model.delete(passphrase("wrong"))
        settle(model)

        assertEquals("wrong passphrase", (model.state.value.dialog as PasskeysDialog.ReauthenticateDelete).error)
        assertFalse("deletePasskeyWithReauth" in client.calls)
    }

    // ── Create and import ───────────────────────────────────────────────────

    @Test
    fun creatingClosesTheDialogAndReloads() {
        val model = viewModel()
        model.startCreate()
        model.create(PasskeyCreation("at:space/personal", "example.org", "ada", PasskeyAlgorithm.Es256))
        settle(model)

        assertNull(model.state.value.dialog)
        assertEquals("Passkey created for example.org.", model.state.value.message)
        assertEquals(listOf(-7L), client.created!!.pubKeyCredParams)
    }

    @Test
    fun aFailedImportStaysInTheDialogWithoutQuotingTheInput() {
        client.importFailure = "bad credential at record 2: $CXF_MARKER"
        val model = viewModel()
        model.startImport()
        val pasted = SecretInput.adopt(CXF_BODY.toCharArray())
        model.importPasted("at:space/personal", pasted)
        settle(model)

        val error = (model.state.value.dialog as PasskeysDialog.Import).error!!
        assertTrue(error.endsWith("(record 2)"))
        assertFalse(error.contains(CXF_MARKER))
        assertTrue(pasted.isWiped)
        assertNoCxfIn(model)
    }

    @Test
    fun anImportOutsideTheImportDialogIsRefusedAndWiped() {
        val model = viewModel()
        val pasted = SecretInput.adopt(CXF_BODY.toCharArray())
        model.importPasted("at:space/personal", pasted)
        settle(model)

        assertTrue(pasted.isWiped)
        assertFalse("importPasskeysCxf" in client.calls)
    }

    @Test
    fun aPastedImportReportsTheCountAndClosesTheDialog() {
        val model = viewModel()
        model.startImport()
        model.importPasted("at:space/team", SecretInput.adopt(CXF_BODY.toCharArray()))
        settle(model)

        assertNull(model.state.value.dialog)
        assertEquals("Imported 2 passkeys.", model.state.value.message)
        assertNoCxfIn(model)
    }

    /** Neither the state nor any field of the ViewModel holds the CXF body. */
    private fun assertNoCxfIn(model: PasskeysViewModel) {
        assertFalse(model.state.value.toString().contains(CXF_MARKER))
        for (field in PasskeysViewModel::class.java.declaredFields) {
            if (Modifier.isStatic(field.modifiers)) continue
            field.isAccessible = true
            val value = field.get(model)
            assertFalse("${field.name} holds the export", value.toString().contains(CXF_MARKER))
        }
    }
}
