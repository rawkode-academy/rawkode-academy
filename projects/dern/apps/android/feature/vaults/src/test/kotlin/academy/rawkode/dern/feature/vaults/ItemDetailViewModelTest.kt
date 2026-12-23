package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.FieldTier
import academy.rawkode.dern.core.ItemField
import academy.rawkode.dern.core.ItemVersionDiffEntry
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.core.SshKeyAlgorithm
import academy.rawkode.dern.core.SshKeyCheck
import academy.rawkode.dern.data.BoundedBytes
import academy.rawkode.dern.data.CopiedClip
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.ItemReference
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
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

/**
 * The item detail's ViewModel: secrecy from Rust, copies through the
 * sensitive clipboard by kind, the live TOTP ticker, history diffs that
 * never carry a secret, attachments through the Storage Access Framework,
 * and everything dropped on a lock.
 */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ItemDetailViewModelTest {
    private val dispatcher = UnconfinedTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(dispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun model(fakes: FakeItemDetail = FakeItemDetail()) =
        ItemDetailViewModel(fakes.dependencies, VAULT, "forge").also { it.reload() }

    private fun ItemDetailViewModel.field(key: String) = state.value.item!!.fields.single { it.key == key }

    @Test
    fun secrecyComesFromTheSourceAndAnUnknownKeyIsSecret() {
        val model = model()

        assertFalse(model.field("username").secret)
        assertTrue(model.field("password").secret)
        assertTrue("an unknown key is secret", model.field("recoveryEmail").secret)
        assertEquals(setOf("password", "totp", "recoveryEmail"), model.state.value.item!!.secretKeys)
    }

    @Test
    fun aDerivedFieldIsSecretWhateverItsKey() {
        val fakes = FakeItemDetail(
            FakeItemDetailSource(
                loginDetail(
                    kind = "#Database",
                    fields = listOf(ItemField("username", "app", false), ItemField("url", "postgres://app:pw@db", true)),
                ),
            ),
        )
        val model = model(fakes)

        assertTrue(model.field("url").secret)
        assertFalse(model.field("username").secret)
    }

    @Test
    fun fieldsAreTieredByTheirType() {
        val model = model()

        assertEquals(FieldTier.PRIMARY, model.field("password").tier)
        assertEquals(FieldTier.SECONDARY, model.field("recoveryEmail").tier)
    }

    @Test
    fun theCountdownSaysWhatWasCopiedAndWhichCodeComesNext() {
        val fakes = FakeItemDetail()
        val model = model(fakes)
        fakes.clipboard.expiry.value = 30_000L

        model.copyField(model.field("password"))
        model.copySectionField(model.state.value.item!!.sections.single().fields.first())

        assertEquals(
            listOf(CopiedClip("Password", ItemReference(VAULT, "forge")), CopiedClip("Recovery code")),
            fakes.clipboard.described,
        )
    }

    @Test
    fun onlyAWholeCardNumberShowsItsEnd() {
        assertEquals("1111", cardEnding(CARD_NUMBER))
        assertNull(cardEnding("411111"))
        assertNull(cardEnding(""))
    }

    @Test
    fun eachCopyGoesThroughTheSensitiveClipboardByKind() {
        val fakes = FakeItemDetail()
        val model = model(fakes)
        model.onStart()
        val item = model.state.value.item!!

        model.copyField(model.field("password"))
        model.copyField(model.field("username"))
        model.copySectionField(item.sections.single().fields.first())
        model.copyTotp("field:totp")
        model.copyUrl(item.urls.single())

        assertEquals(
            listOf(
                // Rust reads the field and decides: the password is a secret, the user name is not.
                "field:password",
                "field:username",
                // A custom field by position, always a secret in Rust.
                "section:0:0:Extra:Recovery code",
                // The live code, as a secret.
                "secret:${SecretCopyKind.TOTP_CODE}:123456",
                // A URL is public.
                "public:https://forge.example",
            ),
            fakes.clipboard.copies,
        )
    }

    @Test
    fun theTotpCodesTickOnlyWhileTheScreenIsStarted() {
        val fakes = FakeItemDetail()
        val model = model(fakes)
        assertTrue(model.state.value.totpCodes.isEmpty())

        model.onStart()
        assertEquals("123456", model.state.value.totpCodes.getValue("field:totp").code)
        assertEquals(17, model.state.value.totpCodes.getValue("section:0:1").remaining)
        val afterStart = fakes.source.totpCalls

        dispatcher.scheduler.advanceTimeBy(1_001L)
        assertTrue("a tick a second", fakes.source.totpCalls > afterStart)

        model.onStop()
        assertTrue("no code kept while stopped", model.state.value.totpCodes.isEmpty())
        val afterStop = fakes.source.totpCalls
        dispatcher.scheduler.advanceTimeBy(5_000L)
        assertEquals(afterStop, fakes.source.totpCalls)
    }

    @Test
    fun anInvalidTotpSecretShowsNoCode() {
        val fakes = FakeItemDetail()
        fakes.source.totpFailure = DernFailure.Failed("invalid")
        val model = model(fakes)
        model.onStart()

        assertNull(model.state.value.totpCodes.getValue("field:totp").code)
        model.copyTotp("field:totp")
        assertTrue(fakes.clipboard.copies.isEmpty())
    }

    @Test
    fun aLockDropsTheItemTheCodesAndEveryDialog() {
        val fakes = FakeItemDetail()
        val model = model(fakes)
        model.onStart()
        model.openHistory()
        model.requestTrash()
        model.requestDownload(model.state.value.item!!.attachments.single())

        fakes.lock.lock()

        val state = model.state.value
        assertNull(state.item)
        assertTrue(state.totpCodes.isEmpty())
        assertNull(state.history)
        assertFalse(state.confirmTrash)
        assertNull(state.pendingDownload)
        // Nothing comes back after the lock.
        model.reload()
        model.copyField(DetailField("password", PASSWORD, true, FieldTier.PRIMARY, false))
        assertNull(model.state.value.item)
        assertTrue(fakes.clipboard.copies.isEmpty())
    }

    @Test
    fun anItemReadWhileDernLocksIsDropped() {
        val fakes = FakeItemDetail()
        fakes.source.onItem = { fakes.lock.lock() }
        val model = model(fakes)

        assertNull(model.state.value.item)
    }

    @Test
    fun historyKeepsNoValuesAndDiffsNeverShowSecrets() {
        val fakes = FakeItemDetail()
        fakes.source.diff = listOf(
            ItemVersionDiffEntry("password", "changed", "old-$PASSWORD", PASSWORD, secret = true),
            // Rust flags it; even if it did not, the item's own rule masks it.
            ItemVersionDiffEntry("recoveryEmail", "changed", "a@old.example", "b@new.example", secret = false),
            ItemVersionDiffEntry("Extra · Recovery code", "added", null, RECOVERY_CODE, secret = false),
            ItemVersionDiffEntry("username", "changed", "al", "alice", secret = false),
        )
        val model = model(fakes)

        model.openHistory()
        val history = model.state.value.history!!
        assertEquals(listOf(3uL, 2uL, 1uL), history.versions.map { it.version })
        assertEquals(2uL, history.versions.first().previous)
        assertNull(history.versions.last().previous)

        model.toggleVersion(history.versions.first())
        assertTrue("diff:2->3" in fakes.source.calls)
        val rows = model.state.value.history!!.diffs.getValue(3uL)
        val text = rows.joinToString { "${it.key} ${it.oldValue} ${it.newValue} ${ItemSheetTexts.change(it)}" }
        for (secret in listOf(PASSWORD, "a@old.example", "b@new.example", RECOVERY_CODE)) {
            assertFalse("$secret leaked into the diff: $text", secret in text)
        }
        assertEquals(listOf(true, true, true, false), rows.map { it.concealed })
        assertEquals(CONCEALED_CHANGE, ItemSheetTexts.change(rows.first()))
        assertEquals("al → alice", ItemSheetTexts.change(rows.last()))
        // The versions' own field values are never in the state.
        assertFalse(PASSWORD in model.state.value.history.toString())
    }

    @Test
    fun restoringAVersionAsksFirst() {
        val fakes = FakeItemDetail()
        val model = model(fakes)
        model.openHistory()
        val older = model.state.value.history!!.versions[1]

        model.requestRestore(older)
        assertFalse(fakes.source.calls.any { it.startsWith("restore") })
        model.dismissRestore()
        assertFalse(fakes.source.calls.any { it.startsWith("restore") })

        model.requestRestore(older)
        model.confirmRestore()
        assertTrue("restore:2" in fakes.source.calls)
        assertNull(model.state.value.history)
    }

    @Test
    fun trashAsksFirstAndThenLeaves() {
        val fakes = FakeItemDetail()
        val model = model(fakes)
        val effects = mutableListOf<ItemDetailEffect>()
        CoroutineScope(dispatcher).launch { model.effect.collect { effects += it } }

        model.requestTrash()
        assertTrue(model.state.value.confirmTrash)
        assertFalse("trash" in fakes.source.calls)

        model.confirmTrash()
        assertTrue("trash" in fakes.source.calls)
        assertTrue(ItemDetailEffect.Closed in effects)
    }

    @Test
    fun aFailedTrashIsReportedAndTheItemStays() {
        val fakes = FakeItemDetail()
        fakes.source.trashFailure = DernFailure.Failed("offline")
        val model = model(fakes)
        val effects = mutableListOf<ItemDetailEffect>()
        CoroutineScope(dispatcher).launch { model.effect.collect { effects += it } }

        model.requestTrash()
        model.confirmTrash()

        assertTrue(effects.any { it is ItemDetailEffect.Failure })
        assertFalse(ItemDetailEffect.Closed in effects)
        assertFalse(model.state.value.busy)
    }

    @Test
    fun favouriteAndArchiveToggle() {
        val fakes = FakeItemDetail()
        val model = model(fakes)

        model.toggleFavorite()
        assertTrue("setFavorite:true" in fakes.source.calls)
        assertTrue(model.state.value.item!!.favorite)

        model.toggleArchived()
        assertTrue("setArchived:true" in fakes.source.calls)
        assertTrue(model.state.value.item!!.archived)
    }

    @Test
    fun aDownloadAsksFirstThenPicksALocalDocumentBeforeDecrypting() {
        val fakes = FakeItemDetail()
        val model = model(fakes)
        val attachment = model.state.value.item!!.attachments.single()

        model.requestDownload(attachment)
        assertEquals(attachment, model.state.value.pendingDownload)
        assertTrue("nothing picked before the confirmation", fakes.documents.steps.isEmpty())
        assertFalse(fakes.source.calls.any { it.startsWith("download") })

        model.confirmDownload()

        assertEquals(Triple("keys.txt", "text/plain", true), fakes.documents.created)
        assertEquals(listOf("pickForCreate", "write"), fakes.documents.steps)
        assertArrayEquals("decrypted".toByteArray(), fakes.documents.written)
        assertTrue("the decrypted bytes are zeroed", fakes.documents.writtenArray!!.all { it == 0.toByte() })
    }

    @Test
    fun aCancelledDownloadDecryptsNothing() {
        val fakes = FakeItemDetail()
        fakes.documents.picked = null
        val model = model(fakes)

        model.requestDownload(model.state.value.item!!.attachments.single())
        model.confirmDownload()

        assertFalse(fakes.source.calls.any { it.startsWith("download") })
    }

    @Test
    fun aLockDuringADownloadDeletesTheDocument() {
        val fakes = FakeItemDetail()
        val model = model(fakes)
        val decrypted = "decrypted".toByteArray()
        fakes.source.download = decrypted
        fakes.source.beforeDownload = { fakes.lock.lock() }

        model.requestDownload(model.state.value.item!!.attachments.single())
        model.confirmDownload()

        assertEquals(listOf("pickForCreate", "delete"), fakes.documents.steps)
        assertTrue("the decrypted bytes are zeroed", decrypted.all { it == 0.toByte() })
    }

    @Test
    fun aPickedFileIsAttachedAndItsBytesZeroed() {
        val fakes = FakeItemDetail()
        val bytes = "%PDF-1.7".toByteArray()
        fakes.documents.opened = BoundedBytes("statement.pdf", bytes)
        val model = model(fakes)

        model.openAddAttachment()
        model.attachFile()

        val (name, mimeType, _) = fakes.source.uploads.single()
        assertEquals("statement.pdf", name)
        assertEquals("application/pdf", mimeType)
        assertArrayEquals("%PDF-1.7".toByteArray(), fakes.source.uploadedCopies.single())
        assertTrue(bytes.all { it == 0.toByte() })
        assertFalse(model.state.value.addingAttachment)
    }

    @Test
    fun typedTextIsAttachedAsUtf8AndWiped() {
        val fakes = FakeItemDetail()
        val model = model(fakes)
        val text = SecretInput.adopt("clé secrète".toCharArray())

        model.attachText("note.txt", text)

        val (name, mimeType, sent) = fakes.source.uploads.single()
        assertEquals("note.txt", name)
        assertEquals("text/plain", mimeType)
        assertEquals("clé secrète", String(fakes.source.uploadedCopies.single(), Charsets.UTF_8))
        assertTrue(text.isWiped)
        assertTrue(sent.all { it == 0.toByte() })
    }

    @Test
    fun deletingAnAttachmentAsksFirst() {
        val fakes = FakeItemDetail()
        val model = model(fakes)
        val attachment = model.state.value.item!!.attachments.single()

        model.requestDeleteAttachment(attachment)
        assertFalse(fakes.source.calls.any { it.startsWith("deleteAttachment") })

        model.confirmDeleteAttachment()
        assertTrue("deleteAttachment:blob-1" in fakes.source.calls)
    }

    @Test
    fun anIdentityCanBecomeTheDefaultContactCardAndSyncFromAContact() {
        val fakes = FakeItemDetail(FakeItemDetailSource(loginDetail(kind = IDENTITY_KIND)))
        fakes.picker.contact = systemContact("Ada Lovelace")
        val model = model(fakes)
        assertFalse(model.state.value.item!!.defaultContactCard)

        model.setDefaultContactCard()
        assertEquals(ContactCardLink(VAULT, "forge"), fakes.links.link)
        assertTrue(model.state.value.item!!.defaultContactCard)

        model.syncFromSystemContact()
        assertEquals("Ada Lovelace", fakes.source.saved.single().name)
        assertEquals("lookup-1", fakes.links.link!!.systemLookupKey)
    }

    @Test
    fun aLoginHasNoContactCardActions() {
        val fakes = FakeItemDetail()
        val model = model(fakes)

        model.setDefaultContactCard()
        model.syncFromSystemContact()

        assertNull(fakes.links.link)
        assertEquals(0, fakes.picker.picks)
    }

    // ── SSH key ───────────────────────────────────────────────────────────

    @Test
    fun aUsableOrUncheckedKeyShowsNoWarningAndOtherItemsAreNotChecked() {
        val login = FakeItemDetail()
        assertNull(model(login).state.value.item!!.sshKey)
        assertFalse("checkSshKey" in login.source.calls)

        val usable = FakeItemDetail(FakeItemDetailSource(sshKeyDetail()).apply { sshKeyCheck = SshKeyCheck.KEYPAIR })
        assertFalse(model(usable).state.value.item!!.unusableSshKey)
        val unchecked = FakeItemDetail(FakeItemDetailSource(sshKeyDetail()))
        assertFalse(model(unchecked).state.value.item!!.unusableSshKey)
    }

    @Test
    fun anUnusableKeyIsReplacedOnlyAfterTheConfirmationAndKeepsEverythingElse() {
        val fakes = FakeItemDetail(FakeItemDetailSource(sshKeyDetail()).apply { sshKeyCheck = SshKeyCheck.NOT_A_KEYPAIR })
        val model = model(fakes)
        val effects = mutableListOf<ItemDetailEffect>()
        CoroutineScope(dispatcher).launch { model.effect.collect { effects += it } }
        assertTrue(model.state.value.item!!.unusableSshKey)

        model.requestNewSshKey()
        assertTrue(model.state.value.confirmNewSshKey)
        assertFalse("nothing generated before the confirmation", "generateSshKey" in fakes.source.calls)

        model.confirmNewSshKey()

        assertEquals(listOf(SshKeyAlgorithm.MLDSA44_ED25519 to "alice@laptop"), fakes.source.generatedSshKeys)
        val saved = fakes.source.saved.single()
        assertEquals(NEW_PRIVATE_KEY, saved.fields.single { it.key == "privateKey" }.value)
        assertEquals("ssh-mldsa44-ed25519 AAAANEW alice@laptop", saved.fields.single { it.key == "publicKey" }.value)
        assertTrue("the new key has no passphrase", saved.fields.none { it.key == "passphrase" })
        assertEquals(listOf("Forge", "#SshKey", NOTES, listOf("work")), listOf(saved.name, saved.kind, saved.notes, saved.tags))
        assertEquals(fakes.source.detail.urls, saved.urls)
        assertEquals(fakes.source.detail.sections, saved.sections)
        assertTrue(ItemDetailEffect.Message(ItemDetailTexts.NEW_SSH_KEY_SAVED) in effects)
        assertFalse("the reloaded item is a keypair", model.state.value.item!!.unusableSshKey)
    }

    @Test
    fun dismissingKeepsTheKeyAndAUsableKeyIsNeverReplaced() {
        val unusable = FakeItemDetail(FakeItemDetailSource(sshKeyDetail()).apply { sshKeyCheck = SshKeyCheck.NOT_A_KEYPAIR })
        val model = model(unusable)
        model.requestNewSshKey()
        model.dismissNewSshKey()
        model.confirmNewSshKey()
        assertTrue(unusable.source.saved.isEmpty())

        val usable = FakeItemDetail(FakeItemDetailSource(sshKeyDetail()).apply { sshKeyCheck = SshKeyCheck.KEYPAIR })
        val other = model(usable)
        other.requestNewSshKey()
        other.confirmNewSshKey()
        assertFalse(other.state.value.confirmNewSshKey)
        assertTrue(usable.source.saved.isEmpty())
    }

    @Test
    fun aClassicKeyIsReplacedByAClassicKey() {
        val detail = sshKeyDetail().let { item ->
            item.copy(fields = item.fields.map { if (it.key == "publicKey") ItemField("publicKey", "ssh-ed25519 AAAAOLD", false) else it })
        }
        val fakes = FakeItemDetail(FakeItemDetailSource(detail).apply { sshKeyCheck = SshKeyCheck.NOT_A_KEYPAIR })
        val model = model(fakes)

        model.requestNewSshKey()
        model.confirmNewSshKey()

        assertEquals(listOf(SshKeyAlgorithm.ED25519 to ""), fakes.source.generatedSshKeys)
    }
}
