package academy.rawkode.dern.settings

import academy.rawkode.dern.autofill.ChromeChannelStatus
import academy.rawkode.dern.autofill.ChromeThirdPartyMode
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.data.AutofillServiceStatus
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.ProtectionChoice
import academy.rawkode.dern.security.SecretInput
import android.os.Looper
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf

/**
 * Account & Security's decisions: the screenshot opt-in lasts until the
 * next lock and is never applied across one, a longer idle timeout always
 * goes through re-authentication, a protection change runs only from its
 * dialog, and the screen shows Rust's clipboard expiry.
 */
@RunWith(AndroidJUnit4::class)
class AccountSecurityViewModelTest {
    private val dependencies = FakeSettingsDependencies()
    private val owner = object : ViewModelStoreOwner {
        override val viewModelStore = ViewModelStore()
    }

    private fun viewModel(): AccountSecurityViewModel =
        ViewModelProvider.create(owner, AccountSecurityViewModel.factory(dependencies))[AccountSecurityViewModel::class]
            .also { idle() }

    private fun idle() = shadowOf(Looper.getMainLooper()).idle()

    private fun secret(text: String) = SecretInput.adopt(text.toCharArray())

    @After
    fun clear() = owner.viewModelStore.clear()

    // ── Screenshots ─────────────────────────────────────────────────────────

    @Test
    fun allowingScreenshotsAsksFirstAndLastsUntilTheNextLock() {
        val viewModel = viewModel()

        viewModel.onScreenshotsToggled(true)
        assertTrue(viewModel.state.value.dialog is AccountSecurityDialog.ConfirmScreenshots)
        assertEquals("nothing is allowed before the confirmation", emptyList<Boolean>(), dependencies.lock.captureRequests)

        viewModel.confirmScreenshots()
        idle()
        assertTrue(dependencies.lock.screenCaptureAllowed.value)
        assertTrue(viewModel.state.value.screenshotsAllowed)
        assertNull(viewModel.state.value.dialog)

        dependencies.lock.lock()
        idle()
        assertFalse(dependencies.lock.screenCaptureAllowed.value)
        assertFalse("the switch shows the reset", viewModel.state.value.screenshotsAllowed)
    }

    @Test
    fun aConfirmationFromBeforeALockAllowsNothing() {
        val viewModel = viewModel()
        viewModel.onScreenshotsToggled(true)

        // A lock lands before the screen has seen it (its collector has
        // not run yet), and the user confirms the stale dialog.
        dependencies.lock.lock()
        viewModel.confirmScreenshots()

        assertEquals(emptyList<Boolean>(), dependencies.lock.captureRequests)
        assertFalse(dependencies.lock.screenCaptureAllowed.value)
        idle()
        assertNull(viewModel.state.value.dialog)
    }

    @Test
    fun aLockThatLandsWhileTheOptInIsAppliedTakesItBack() {
        val viewModel = viewModel()
        viewModel.onScreenshotsToggled(true)
        // The lock fan-out runs its reset before the opt-in lands.
        dependencies.lock.onCaptureRequest = { allowed -> if (allowed) dependencies.lock.lockEpoch.value += 1 }

        viewModel.confirmScreenshots()

        assertEquals(listOf(true, false), dependencies.lock.captureRequests)
        assertFalse(dependencies.lock.screenCaptureAllowed.value)
    }

    @Test
    fun turningScreenshotsOffAppliesAtOnce() {
        val viewModel = viewModel()
        dependencies.lock.screenCaptureAllowed.value = true
        idle()

        viewModel.onScreenshotsToggled(false)

        assertNull(viewModel.state.value.dialog)
        assertFalse(dependencies.lock.screenCaptureAllowed.value)
    }

    // ── Idle timeout ────────────────────────────────────────────────────────

    @Test
    fun aShorterTimeoutAppliesAtOnce() {
        val viewModel = viewModel()
        assertEquals(300uL, viewModel.state.value.idleTimeoutSeconds)

        viewModel.onIdleTimeoutPicked(60uL)
        idle()

        assertNull(viewModel.state.value.dialog)
        assertEquals(listOf<Pair<ULong, String?>>(60uL to null), dependencies.accountSecurity.timeoutChanges)
        assertEquals(60uL, viewModel.state.value.idleTimeoutSeconds)
    }

    @Test
    fun aLongerTimeoutCannotBeSetWithoutReauthentication() {
        val viewModel = viewModel()

        viewModel.onIdleTimeoutPicked(1800uL)
        idle()

        assertEquals(AccountSecurityDialog.LoosenIdleTimeout(1800uL), viewModel.state.value.dialog)
        assertEquals("nothing reaches Rust before the proof", emptyList<Pair<ULong, String?>>(), dependencies.accountSecurity.timeoutChanges)

        viewModel.confirmLongerIdleTimeout(secret("my passphrase"))
        idle()

        assertEquals(listOf<Pair<ULong, String?>>(1800uL to "my passphrase"), dependencies.accountSecurity.timeoutChanges)
        assertEquals(1800uL, viewModel.state.value.idleTimeoutSeconds)
        assertNull(viewModel.state.value.dialog)
    }

    @Test
    fun aRefusedProofKeepsTheTimeoutAndShowsRustsReason() {
        val viewModel = viewModel()
        viewModel.onIdleTimeoutPicked(900uL)
        idle()
        dependencies.accountSecurity.failure = DernFailure.Failed("Wrong passphrase. 4 attempts left.")
        val passphrase = secret("wrong")

        viewModel.confirmLongerIdleTimeout(passphrase)
        idle()

        assertEquals("Wrong passphrase. 4 attempts left.", viewModel.state.value.dialogError)
        assertEquals(300uL, viewModel.state.value.idleTimeoutSeconds)
        assertTrue(passphrase.isWiped)
    }

    @Test
    fun aProofWithoutItsDialogIsWipedAndIgnored() {
        val viewModel = viewModel()
        val passphrase = secret("my passphrase")

        viewModel.confirmLongerIdleTimeout(passphrase)
        idle()

        assertTrue(passphrase.isWiped)
        assertEquals(emptyList<Pair<ULong, String?>>(), dependencies.accountSecurity.timeoutChanges)
    }

    // ── Keep unlocked briefly in background ─────────────────────────────────

    @Test
    fun keepingUnlockedInBackgroundIsOffAsRustSays() {
        val viewModel = viewModel()

        assertEquals(0uL, viewModel.state.value.backgroundGraceSeconds)
    }

    @Test
    fun keepingUnlockedInBackgroundCannotBeTurnedOnWithoutReauthentication() {
        val viewModel = viewModel()

        viewModel.onKeepUnlockedInBackgroundToggled(true)
        idle()

        assertEquals(AccountSecurityDialog.KeepUnlockedInBackground, viewModel.state.value.dialog)
        assertEquals("nothing reaches Rust before the proof", emptyList<Pair<Boolean, String?>>(), dependencies.accountSecurity.graceChanges)

        viewModel.confirmKeepUnlockedInBackground(secret("my passphrase"))
        idle()

        assertEquals(listOf<Pair<Boolean, String?>>(true to "my passphrase"), dependencies.accountSecurity.graceChanges)
        assertEquals("the switch shows Rust's grace", 300uL, viewModel.state.value.backgroundGraceSeconds)
        assertNull(viewModel.state.value.dialog)
    }

    @Test
    fun aRefusedProofKeepsDernLockingInTheBackground() {
        val viewModel = viewModel()
        viewModel.onKeepUnlockedInBackgroundToggled(true)
        idle()
        dependencies.accountSecurity.failure = DernFailure.Failed("Wrong passphrase. 4 attempts left.")
        val passphrase = secret("wrong")

        viewModel.confirmKeepUnlockedInBackground(passphrase)
        idle()

        assertEquals("Wrong passphrase. 4 attempts left.", viewModel.state.value.dialogError)
        assertEquals(0uL, viewModel.state.value.backgroundGraceSeconds)
        assertTrue(passphrase.isWiped)
    }

    @Test
    fun turningKeepUnlockedOffAppliesAtOnce() {
        dependencies.accountSecurity.grace = 300uL
        val viewModel = viewModel()

        viewModel.onKeepUnlockedInBackgroundToggled(false)
        idle()

        assertNull(viewModel.state.value.dialog)
        assertEquals(listOf<Pair<Boolean, String?>>(false to null), dependencies.accountSecurity.graceChanges)
        assertEquals(0uL, viewModel.state.value.backgroundGraceSeconds)
    }

    @Test
    fun aKeepUnlockedProofWithoutItsDialogIsWipedAndIgnored() {
        val viewModel = viewModel()
        val passphrase = secret("my passphrase")

        viewModel.confirmKeepUnlockedInBackground(passphrase)
        idle()

        assertTrue(passphrase.isWiped)
        assertTrue(dependencies.accountSecurity.graceChanges.isEmpty())
    }

    @Test
    fun theGraceShownFollowsTheIdleTimeoutRustStored() {
        dependencies.accountSecurity.grace = 300uL
        val viewModel = viewModel()

        viewModel.onIdleTimeoutPicked(60uL)
        idle()

        assertEquals(60uL, viewModel.state.value.backgroundGraceSeconds)
    }

    // ── Keyring protection ──────────────────────────────────────────────────

    @Test
    fun aProtectionChangeRunsFromItsDialogWithTheCurrentProof() {
        val viewModel = viewModel()

        viewModel.onChangeProtection()
        viewModel.changeProtection(secret("current one"), ProtectionChoice.Passphrase(secret("a new passphrase")))
        idle()

        assertEquals(listOf<Pair<String?, String>>("current one" to "passphrase:a new passphrase"), dependencies.accountSecurity.changes)
        assertNull(viewModel.state.value.dialog)
        assertEquals("Dern now unlocks with your new passphrase.", viewModel.state.value.message)
    }

    @Test
    fun aProtectionChangeWithoutItsDialogDoesNothingAndWipes() {
        val viewModel = viewModel()
        val current = secret("current one")
        val replacement = secret("a new passphrase")

        viewModel.changeProtection(current, ProtectionChoice.Passphrase(replacement))
        idle()

        assertEquals(emptyList<Pair<String?, String>>(), dependencies.accountSecurity.changes)
        assertTrue(current.isWiped)
        assertTrue(replacement.isWiped)
    }

    @Test
    fun aFailedChangeKeepsTheDialogWithRustsReason() {
        val viewModel = viewModel()
        dependencies.accountSecurity.failure = DernFailure.Failed("Wrong passphrase.")

        viewModel.onChangeProtection()
        viewModel.changeProtection(null, ProtectionChoice.DeviceKey(biometricOnly = false))
        idle()

        assertEquals(AccountSecurityDialog.ChangeProtection, viewModel.state.value.dialog)
        assertEquals("Wrong passphrase.", viewModel.state.value.dialogError)
        assertFalse(viewModel.state.value.busy)
    }

    // ── Clipboard, lock, copies ─────────────────────────────────────────────

    @Test
    fun theClipboardExpiryIsRustsAndClearNowWipes() {
        val viewModel = viewModel()
        assertEquals(30uL, viewModel.state.value.clipboardExpirySeconds)

        viewModel.clearClipboard()
        idle()

        assertEquals(1, dependencies.clipboard.clears)
    }

    @Test
    fun lockNowLocksExplicitly() {
        viewModel().lockNow()
        assertEquals(listOf(LockReason.EXPLICIT), dependencies.lock.lockReasons)
    }

    @Test
    fun theTrustAnchorAndDidAreCopiedAsPublicValues() {
        val viewModel = viewModel()

        viewModel.copyTrustAnchor()
        viewModel.copyDid()
        idle()

        assertEquals(listOf("trust-anchor-fingerprint", "did:plc:first"), dependencies.clipboard.publicCopies)
    }

    @Test
    fun aLockDropsWhatTheScreenLoaded() {
        val viewModel = viewModel()
        viewModel.onChangeProtection()
        assertEquals("did:plc:first", viewModel.state.value.account?.did)

        dependencies.lock.lock()
        idle()

        assertNull(viewModel.state.value.account)
        assertNull(viewModel.state.value.trustAnchor)
        assertNull(viewModel.state.value.dialog)
    }

    // ── Autofill & Passkeys ─────────────────────────────────────────────────

    @Test
    fun theAutofillCardReadsTheStatusEachTime() {
        val viewModel = viewModel()
        viewModel.refreshAutofill()
        idle()
        assertEquals(AutofillServiceStatus(supported = true, enabled = false), viewModel.state.value.autofill?.status)

        dependencies.autofill.status = AutofillServiceStatus(supported = true, enabled = true)
        dependencies.autofill.channels = listOf(ChromeChannelStatus("com.android.chrome", "Chrome", ChromeThirdPartyMode.DISABLED))
        viewModel.refreshAutofill()
        idle()

        assertEquals(2, dependencies.autofill.statusReads)
        assertTrue(viewModel.state.value.autofill!!.status.enabled)
        assertEquals("com.android.chrome", viewModel.state.value.autofill!!.chromeChannels.single().packageName)
    }
}
