package academy.rawkode.dern.feature.passkeys

import academy.rawkode.dern.core.ReauthScope
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.data.BoundedBytes
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * The Passkeys operations over the real repository and re-authentication
 * helper: deleting needs a fresh re-authentication, the CXF export needs the
 * risk acknowledgement and a re-authentication and goes only to the picked
 * document, and every mutation clears the autofill login index.
 */
@RunWith(RobolectricTestRunner::class)
@Config(manifest = Config.NONE)
class PasskeysServiceTest {
    private val harness = PasskeysHarness()
    private val client = harness.client
    private val service = harness.service

    private fun passphrase(text: String = CORRECT_PASSPHRASE) = SecretInput.adopt(text.toCharArray())

    private inline fun <reified F : DernFailure> assertFails(block: () -> Unit): F {
        try {
            block()
        } catch (e: DernFailure) {
            if (e is F) return e
            throw AssertionError("expected ${F::class.simpleName}, got $e", e)
        }
        fail("expected ${F::class.simpleName}")
        error("unreachable")
    }

    /** No call that skips Rust's re-authentication ticket is ever made. */
    private fun assertNoUngatedCall() {
        assertFalse(client.calls.toString(), "deletePasskey" in client.calls)
        assertFalse(client.calls.toString(), "exportPasskeysCxf" in client.calls)
    }

    // ── Delete ──────────────────────────────────────────────────────────────

    @Test
    fun deletingSpendsADeletePasskeyTicketFromAFreshReauthentication() {
        val secret = passphrase()
        runBlocking { service.delete(passkey(), secret) }

        assertEquals(
            listOf("unlockMethod", "beginReauth", "completeReauth", "deletePasskeyWithReauth"),
            client.calls,
        )
        assertEquals(listOf(ReauthScope.DELETE_PASSKEY to false), client.beginScopes)
        assertEquals(ReauthScope.DELETE_PASSKEY, client.deleteTicket!!.scope)
        assertEquals(listOf("at:space/personal", "item-example.com-ada", "credential-example.com-ada"), client.deleted)
        assertTrue("the passphrase is wiped", secret.isWiped)
        assertEquals(listOf("clearLoginIndex after deletePasskeyWithReauth"), harness.hooks)
        assertNoUngatedCall()
    }

    @Test
    fun aWrongPassphraseDeletesNothing() {
        val secret = passphrase("not it")
        assertFails<DernFailure.Failed> { runBlocking { service.delete(passkey(), secret) } }

        assertFalse("deletePasskeyWithReauth" in client.calls)
        assertTrue(secret.isWiped)
        assertTrue("nothing changed, so the index stays", harness.hooks.isEmpty())
        assertNoUngatedCall()
    }

    @Test
    fun anEmptyPassphraseIsNeverSentAndDeletesNothing() {
        assertFails<DernFailure.Failed> { runBlocking { service.delete(passkey(), SecretInput.empty()) } }
        assertFails<DernFailure.Failed> { runBlocking { service.delete(passkey(), null) } }

        assertFalse("completeReauth" in client.calls)
        assertFalse("deletePasskeyWithReauth" in client.calls)
    }

    @Test
    fun aDeviceKeyUserDeletesOnlyAfterTheSystemPrompt() {
        client.unlockMethod = UnlockMethod.DEVICE_KEY
        runBlocking { service.delete(passkey(), null) }

        assertEquals(listOf("sign:Delete a passkey"), harness.deviceKeys.prompts)
        assertEquals(ReauthScope.DELETE_PASSKEY, client.deleteTicket!!.scope)

        client.calls.clear()
        harness.presence.refuse = true
        assertFails<DernFailure.Failed> { runBlocking { service.delete(passkey(), null) } }
        assertFalse("a cancelled prompt deletes nothing", "deletePasskeyWithReauth" in client.calls)
        assertNoUngatedCall()
    }

    // ── CXF export ──────────────────────────────────────────────────────────

    @Test
    fun anExportWithoutTheAcknowledgementIsRefusedBeforeAnythingIsAsked() {
        val secret = passphrase()
        val failure = assertFails<DernFailure.Failed> { runBlocking { service.exportCxf(false, secret) } }

        assertEquals(RepositoryPasskeysService.RISK_TEXT, failure.userMessage)
        assertTrue("no picker opened", harness.documents.steps.isEmpty())
        assertTrue("no call reached Rust", client.calls.isEmpty())
        assertTrue(secret.isWiped)
    }

    @Test
    fun anExportPicksTheFileThenReauthenticatesWithTheAcknowledgementAndWritesTheBodyThere() {
        harness.documents.duringPick = { harness.documents.steps += "calls so far: ${client.calls}" }
        val secret = passphrase()
        val written = runBlocking { service.exportCxf(true, secret) }

        assertTrue(written)
        assertEquals(
            listOf(
                "pickForCreate:${RepositoryPasskeysService.CXF_FILE_NAME}:application/json",
                "calls so far: []",
                "write",
            ),
            harness.documents.steps,
        )
        assertEquals("a plaintext export hints the picker to local storage", true, harness.documents.localOnly)
        assertEquals(
            listOf("unlockMethod", "beginReauth", "completeReauth", "exportPasskeysCxfWithReauth"),
            client.calls,
        )
        assertEquals("Rust records the acknowledgement in the challenge", listOf(ReauthScope.EXPORT to true), client.beginScopes)
        assertEquals(ReauthScope.EXPORT, client.exportTicket!!.scope)
        assertNull("every vault is exported", client.exportVault)
        assertArrayEquals(CXF_BODY.encodeToByteArray(), harness.documents.written)
        assertTrue("the written bytes are zeroed", harness.documents.writtenArray!!.all { it == 0.toByte() })
        assertTrue(secret.isWiped)
        assertNoUngatedCall()
    }

    @Test
    fun aCancelledPickerExportsNothing() {
        harness.documents.picked = null
        val secret = passphrase()

        assertFalse(runBlocking { service.exportCxf(true, secret) })
        assertTrue("nothing reached Rust", client.calls.isEmpty())
        assertTrue(secret.isWiped)
    }

    @Test
    fun aLockWhileThePickerIsOpenExportsNothingAndDeletesTheDocument() {
        harness.documents.duringPick = { harness.lock.lockNow(academy.rawkode.dern.core.LockReason.EXPLICIT) }
        val secret = passphrase()

        assertFails<DernFailure.Locked> { runBlocking { service.exportCxf(true, secret) } }
        assertFalse("exportPasskeysCxfWithReauth" in client.calls)
        assertEquals("delete", harness.documents.steps.last())
        assertNull(harness.documents.written)
        assertTrue(secret.isWiped)
    }

    @Test
    fun aFailedReauthenticationExportsNothingAndDeletesTheDocument() {
        assertFails<DernFailure.Failed> { runBlocking { service.exportCxf(true, passphrase("wrong")) } }

        assertFalse("exportPasskeysCxfWithReauth" in client.calls)
        assertEquals(listOf("pickForCreate:dern-passkeys.cxf.json:application/json", "delete"), harness.documents.steps)
    }

    // ── Create and import ───────────────────────────────────────────────────

    @Test
    fun creatingUsesTheChosenAlgorithmAndClearsTheLoginIndex() {
        val created = runBlocking {
            service.create(PasskeyCreation("at:space/team", "  example.org ", " ada ", PasskeyAlgorithm.MlDsa44))
        }

        val params = client.created!!
        assertEquals("example.org", params.rpId)
        assertEquals("https://example.org", params.origin)
        assertEquals("ada", params.userName)
        assertEquals("at:space/team", params.vault)
        assertEquals(listOf(-48L), params.pubKeyCredParams)
        assertEquals("example.org", created.rpId)
        assertEquals(listOf("clearLoginIndex after createPasskey"), harness.hooks)
    }

    @Test
    fun theDefaultAlgorithmIsTheRepositorysMlDsa65() {
        assertEquals(DernRepository.ML_DSA_65, PasskeyAlgorithm.Default.coseIdentifier)
        runBlocking { service.create(PasskeyCreation("at:space/personal", "example.org", "ada")) }
        assertEquals(listOf(DernRepository.ML_DSA_65), client.created!!.pubKeyCredParams)
    }

    @Test
    fun aBlankSiteOrUserNameCreatesNothing() {
        assertFails<DernFailure.Failed> {
            runBlocking { service.create(PasskeyCreation("at:space/personal", " ", "ada")) }
        }
        assertTrue(client.calls.isEmpty())
    }

    @Test
    fun aPastedImportGoesToTheChosenVaultWipesThePasteAndClearsTheLoginIndex() {
        val pasted = SecretInput.adopt(CXF_BODY.toCharArray())
        val imported = runBlocking { service.importCxf("at:space/team", pasted) }

        assertEquals(2, imported)
        assertEquals("at:space/team", client.importedVault)
        assertEquals(CXF_BODY, client.importedJson)
        assertTrue(pasted.isWiped)
        assertEquals(listOf("clearLoginIndex after importPasskeysCxf"), harness.hooks)
    }

    @Test
    fun importErrorsNeverQuoteTheInput() {
        client.importFailure = "invalid credential at record 3: {\"key\":\"$CXF_MARKER\"}"
        val failure = assertFails<DernFailure.ImportFailed> {
            runBlocking { service.importCxf("at:space/team", SecretInput.adopt(CXF_BODY.toCharArray())) }
        }

        assertEquals(3, failure.recordNumber)
        assertFalse(failure.userMessage.contains(CXF_MARKER))
        assertTrue("a failed import changed nothing", harness.hooks.isEmpty())
    }

    @Test
    fun anEmptyPasteIsRefusedWithoutCallingRust() {
        assertFails<DernFailure.Failed> { runBlocking { service.importCxf("at:space/team", SecretInput.empty()) } }
        assertTrue(client.calls.isEmpty())
    }

    @Test
    fun aFileImportReadsThePickedFileZeroesItsBytesAndClearsTheLoginIndex() {
        val bytes = CXF_BODY.encodeToByteArray()
        harness.documents.opened = BoundedBytes("passkeys.json", bytes)

        assertEquals(2, runBlocking { service.importCxfFile("at:space/personal") })
        assertEquals(listOf("pickForOpen:application/json,text/plain"), harness.documents.steps)
        assertEquals(CXF_BODY, client.importedJson)
        assertTrue("the file's bytes are zeroed", bytes.all { it == 0.toByte() })
        assertEquals(listOf("clearLoginIndex after importPasskeysCxf"), harness.hooks)
    }

    @Test
    fun aFileThatIsNotTextFailsWithoutQuotingIt() {
        harness.documents.opened = BoundedBytes("passkeys.json", byteArrayOf(0xC3.toByte(), 0x28))

        assertFails<DernFailure.ImportFailed> { runBlocking { service.importCxfFile("at:space/personal") } }
        assertTrue(client.calls.isEmpty())
    }

    @Test
    fun aLockWhileTheOpenPickerIsShownImportsNothing() {
        val bytes = CXF_BODY.encodeToByteArray()
        harness.documents.opened = BoundedBytes("passkeys.json", bytes)
        harness.documents.duringPick = { harness.lock.lockNow(academy.rawkode.dern.core.LockReason.EXPLICIT) }

        assertFails<DernFailure.Locked> { runBlocking { service.importCxfFile("at:space/personal") } }
        assertFalse("importPasskeysCxf" in client.calls)
        assertTrue(bytes.all { it == 0.toByte() })
    }

    @Test
    fun aCancelledOpenPickerImportsNothing() {
        assertNull(runBlocking { service.importCxfFile("at:space/personal") })
        assertTrue(client.calls.isEmpty())
    }

    // ── Reads ───────────────────────────────────────────────────────────────

    @Test
    fun passkeysAreSortedBySiteThenUserName() {
        client.passkeys = listOf(passkey("b.example", "zed"), passkey("A.example", "ada"), passkey("b.example", "amy"))
        val listed = runBlocking { service.passkeys() }
        assertEquals(listOf("A.example/ada", "b.example/amy", "b.example/zed"), listed.map { "${it.rpId}/${it.userName}" })
    }

    @Test
    fun onlyVaultsThisAccountCanWriteAreOffered() {
        val vaults = runBlocking { service.writableVaults() }
        assertEquals(listOf("Personal", "Team"), vaults.map { it.name })
        assertEquals("the cached list is enough", listOf("cachedVaults"), client.calls)
    }
}
