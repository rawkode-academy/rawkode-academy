package academy.rawkode.dern.purge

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
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * The purge sheet's view model over the real repository and protection
 * helper: the typed DID gates the purge, a signed-in purge needs a fresh
 * Rust `Purge` ticket, the Keystore key is deleted before the app resets,
 * and the summary outlives the sheet.
 */
@RunWith(RobolectricTestRunner::class)
@Config(manifest = Config.NONE)
class PdsPurgeViewModelTest {
    private val harness = PurgeHarness()
    private val client = harness.client
    private val holderOwner = object : ViewModelStoreOwner {
        override val viewModelStore = ViewModelStore()
    }
    private val sheetOwner = object : ViewModelStoreOwner {
        override val viewModelStore = ViewModelStore()
    }
    private val holder = ViewModelProvider.create(
        holderOwner,
        viewModelFactory { initializer { PurgeSummaryHolder() } },
    )[PurgeSummaryHolder::class]

    @After
    fun clearStores() {
        sheetOwner.viewModelStore.clear()
        holderOwner.viewModelStore.clear()
    }

    private fun viewModel(mode: PurgeMode): PdsPurgeViewModel {
        val model = ViewModelProvider.create(
            sheetOwner,
            viewModelFactory { initializer { PdsPurgeViewModel(mode, harness.service, holder) } },
        )[PdsPurgeViewModel::class]
        settle(model)
        return model
    }

    /** Runs the main looper until the repository's background calls finished. */
    private fun settle(model: PdsPurgeViewModel, until: (PdsPurgeUiState) -> Boolean = { !it.busy }) {
        repeat(500) {
            shadowOf(Looper.getMainLooper()).idle()
            if (until(model.state.value)) return
            Thread.sleep(5)
        }
        throw AssertionError("the state never settled: ${model.state.value}")
    }

    private fun settleUntil(condition: () -> Boolean) {
        repeat(500) {
            shadowOf(Looper.getMainLooper()).idle()
            if (condition()) return
            Thread.sleep(5)
        }
        throw AssertionError("never happened; events: ${harness.events}")
    }

    private fun secret(text: String) = SecretInput.adopt(text.toCharArray())

    @Test
    fun theSignedInSheetPreviewsTheAccountOnOpenAndAsksForThePassphrase() {
        val model = viewModel(PurgeMode.SignedIn)

        val state = model.state.value
        assertEquals(PurgePlan.of(purgeSummary()), state.plan)
        assertEquals(2, state.plan!!.vaultSpaces)
        assertTrue("a passphrase keyring shows the passphrase field", state.passphraseRequired)
        assertTrue(client.calls.contains("previewPurgePds"))
    }

    @Test
    fun aDeviceKeyKeyringAsksForTheSystemPromptInstead() {
        client.unlockMethod = UnlockMethod.DEVICE_KEY
        val model = viewModel(PurgeMode.SignedIn)
        assertFalse(model.state.value.passphraseRequired)
    }

    @Test
    fun thePurgeIsDisabledUntilTheDidMatchesExactly() {
        val model = viewModel(PurgeMode.SignedIn)
        val nearMisses = listOf(
            "",
            "did:plc:alice7exampl",
            " $ACCOUNT_DID",
            "$ACCOUNT_DID ",
            ACCOUNT_DID.uppercase(),
            "$ACCOUNT_DID\n",
        )
        for (typed in nearMisses) {
            model.onEvent(PdsPurgeEvent.ConfirmationChanged(typed))
            assertFalse("'$typed' must not enable the purge", model.state.value.canPurge(passphraseGiven = true))

            val passphrase = secret(CORRECT_PASSPHRASE)
            model.onEvent(PdsPurgeEvent.Purge(passphrase))
            settle(model)
            assertTrue("a refused purge wipes the passphrase", passphrase.isWiped)
        }
        assertFalse("nothing was purged", client.calls.contains("purgePdsAndResetWithReauth"))
        assertTrue("nothing was even re-authenticated", client.beginScopes.isEmpty())

        model.onEvent(PdsPurgeEvent.ConfirmationChanged(ACCOUNT_DID))
        assertTrue(model.state.value.canPurge(passphraseGiven = true))
        assertFalse("a passphrase keyring also needs the passphrase", model.state.value.canPurge(passphraseGiven = false))
    }

    @Test
    fun aSignedInPurgeReauthenticatesDeletesTheKeystoreKeyThenResetsAndPublishesTheSummary() {
        val model = viewModel(PurgeMode.SignedIn)
        model.onEvent(PdsPurgeEvent.ConfirmationChanged(ACCOUNT_DID))
        val passphrase = secret(CORRECT_PASSPHRASE)

        model.onEvent(PdsPurgeEvent.Purge(passphrase))
        settleUntil { holder.summary.value != null && !model.state.value.purging }

        assertEquals(listOf(ReauthScope.PURGE), client.beginScopes)
        assertEquals(ReauthScope.PURGE, client.purgeTicket!!.scope)
        assertEquals(listOf(ACCOUNT_DID, true), client.purgeArguments)
        val afterPurge = harness.events.dropWhile { it != "client:purgePdsAndResetWithReauth" }
        assertEquals(
            "the Keystore key is deleted, then the app resets",
            listOf("client:purgePdsAndResetWithReauth", "deleteStoredKey", "onAccountReset"),
            afterPurge,
        )
        assertFalse(harness.deviceKeys.stored)
        assertTrue("the passphrase is wiped", passphrase.isWiped)
        assertEquals(PurgeSummary.of(purgeSummary()), holder.summary.value)
        assertTrue(model.state.value.finished)
    }

    @Test
    fun aDeviceKeyPurgeAsksTheSystemPromptNamingThePurge() {
        client.unlockMethod = UnlockMethod.DEVICE_KEY
        val model = viewModel(PurgeMode.SignedIn)
        model.onEvent(PdsPurgeEvent.ConfirmationChanged(ACCOUNT_DID))

        model.onEvent(PdsPurgeEvent.Purge(null))
        settleUntil { holder.summary.value != null }

        assertTrue(harness.deviceKeys.prompts.contains("sign:Delete all Dern data"))
        assertTrue(harness.events.contains("deleteStoredKey"))
    }

    @Test
    fun aWrongPassphraseShowsRustsMessageAndPurgesNothing() {
        val model = viewModel(PurgeMode.SignedIn)
        model.onEvent(PdsPurgeEvent.ConfirmationChanged(ACCOUNT_DID))

        model.onEvent(PdsPurgeEvent.Purge(secret("wrong guess")))
        settle(model)

        assertNotNull(model.state.value.errorMessage)
        assertFalse(client.calls.contains("purgePdsAndResetWithReauth"))
        assertFalse(harness.events.contains("deleteStoredKey"))
        assertFalse(harness.events.contains("onAccountReset"))
        assertNull(holder.summary.value)
    }

    @Test
    fun theSummaryOutlivesTheSheetThatStartedThePurge() {
        val model = viewModel(PurgeMode.SignedIn)
        model.onEvent(PdsPurgeEvent.ConfirmationChanged(ACCOUNT_DID))
        // Rust locks for the purge while the call runs, which ends the
        // session and clears the sheet's store before the call returns.
        client.during["purgePdsAndResetWithReauth"] = { harness.lock.epoch.value += 1 }

        model.onEvent(PdsPurgeEvent.Purge(secret(CORRECT_PASSPHRASE)))
        sheetOwner.viewModelStore.clear()
        settleUntil { holder.summary.value != null }

        assertEquals(PurgeSummary.of(purgeSummary()), holder.summary.value)
        assertTrue(harness.events.contains("deleteStoredKey"))
        holder.dismiss()
        assertNull(holder.summary.value)
    }

    @Test
    fun theSummaryHoldsCountsOnly() {
        val fields = PurgeSummary::class.java.declaredFields.filterNot { java.lang.reflect.Modifier.isStatic(it.modifiers) }
        assertTrue(fields.isNotEmpty())
        for (field in fields) assertEquals("${field.name} is a count", Int::class.javaPrimitiveType, field.type)

        val text = summaryText(PurgeSummary.of(purgeSummary()))
        assertFalse(text.contains(ACCOUNT_DID))
        assertFalse(text.contains("at:space"))
        assertTrue(text.contains("4 public records"))
        assertTrue(text.contains("17 space records"))
    }

    @Test
    fun aSignedOutPurgeSignsInPreviewsAndResetsThisDevice() {
        val model = viewModel(PurgeMode.SignedOut)
        assertNull("nothing is previewed before a handle", model.state.value.plan)
        assertFalse(model.state.value.canInspect)

        model.onEvent(PdsPurgeEvent.HandleChanged("  alice.example  "))
        model.onEvent(PdsPurgeEvent.Inspect)
        settle(model)

        assertEquals("alice.example", client.previewHandle)
        assertEquals(ACCOUNT_DID, model.state.value.plan!!.did)
        assertFalse("signed out has no passphrase: the PDS sign-in is the authority", model.state.value.passphraseRequired)

        model.onEvent(PdsPurgeEvent.ConfirmationChanged("did:plc:alice"))
        model.onEvent(PdsPurgeEvent.Purge(null))
        settle(model)
        assertFalse(client.calls.contains("purgePdsWithSignIn"))

        model.onEvent(PdsPurgeEvent.ConfirmationChanged(ACCOUNT_DID))
        model.onEvent(PdsPurgeEvent.Purge(null))
        settleUntil { holder.summary.value != null }

        assertEquals(listOf("alice.example", ACCOUNT_DID), client.purgeArguments)
        val afterPurge = harness.events.dropWhile { it != "client:purgePdsWithSignIn" }
        assertEquals(listOf("client:purgePdsWithSignIn", "deleteStoredKey", "onAccountReset"), afterPurge)
        assertTrue("every sign-in ends", harness.signInsEnded.size >= 2)
    }

    /** A signed-out sheet whose preview sign-in waits in the browser until [browser] opens. */
    private fun signingIn(browser: CountDownLatch): PdsPurgeViewModel {
        client.during["previewPurgePdsWithSignIn"] = { browser.await(5, TimeUnit.SECONDS) }
        val model = viewModel(PurgeMode.SignedOut)
        model.onEvent(PdsPurgeEvent.HandleChanged("alice.example"))
        model.onEvent(PdsPurgeEvent.Inspect)
        settleUntil { client.calls.contains("previewPurgePdsWithSignIn") }
        return model
    }

    private fun cancels() = client.calls.count { it == "cancelPendingOauth" }

    @Test
    fun closingTheSignedOutSheetCancelsItsPendingSignInBeforeItReturns() {
        val browser = CountDownLatch(1)
        val model = signingIn(browser)
        model.onEvent(PdsPurgeEvent.Close)
        // At once, not later: a cancel that landed after the user started
        // another sign-in would end that one instead.
        assertEquals(1, cancels())
        sheetOwner.viewModelStore.clear()
        assertEquals("the sheet cancels once", 1, cancels())
        browser.countDown()
    }

    @Test
    fun aSheetClearedWithoutClosingStillCancelsItsPendingSignIn() {
        val browser = CountDownLatch(1)
        signingIn(browser)
        // The activity is recreated under the sheet: no Close, only a clear.
        sheetOwner.viewModelStore.clear()
        assertEquals(1, cancels())
        browser.countDown()
    }

    @Test
    fun closingTheSignedOutSheetWithNoSignInOfItsOwnCancelsNothing() {
        val model = viewModel(PurgeMode.SignedOut)
        model.onEvent(PdsPurgeEvent.HandleChanged("alice.example"))
        model.onEvent(PdsPurgeEvent.Inspect)
        settle(model) { it.plan != null }
        // The preview's sign-in returned: any sign-in pending now is
        // someone else's, such as one the welcome screen started.
        model.onEvent(PdsPurgeEvent.Close)
        sheetOwner.viewModelStore.clear()
        shadowOf(Looper.getMainLooper()).idle()
        assertEquals(0, cancels())
    }

    @Test
    fun closingTheSignedInPageLeavesAnyOtherSignInAlone() {
        val model = viewModel(PurgeMode.SignedIn)
        model.onEvent(PdsPurgeEvent.Close)
        settle(model)
        shadowOf(Looper.getMainLooper()).idle()
        assertFalse(client.calls.contains("cancelPendingOauth"))
    }

    @Test
    fun aLockDropsThePlanAndTheTypedDid() {
        val model = viewModel(PurgeMode.SignedIn)
        model.onEvent(PdsPurgeEvent.ConfirmationChanged(ACCOUNT_DID))

        harness.lock.epoch.value += 1
        shadowOf(Looper.getMainLooper()).idle()

        assertNull(model.state.value.plan)
        assertEquals("", model.state.value.confirmation)
        assertFalse(model.state.value.canPurge(passphraseGiven = true))
    }
}
