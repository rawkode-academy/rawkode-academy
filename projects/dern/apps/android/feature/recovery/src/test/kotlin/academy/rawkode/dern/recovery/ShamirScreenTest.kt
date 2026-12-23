package academy.rawkode.dern.recovery

import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.qr.QrMatrix
import academy.rawkode.dern.ui.secure.LocalWindowProtection
import academy.rawkode.dern.ui.secure.WindowProtection
import academy.rawkode.dern.ui.text.DernSecretEditText
import academy.rawkode.dern.ui.text.SECRET_IME_FLAGS
import academy.rawkode.dern.ui.text.SECRET_MASK
import academy.rawkode.dern.ui.text.SecretFieldMode
import academy.rawkode.dern.ui.text.secretInputType
import academy.rawkode.dern.ui.theme.DernTheme
import android.Manifest
import android.app.Application
import android.os.Looper
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf

/**
 * The recovery shares screen over a fake Rust: the recovered secret is
 * masked until revealed and copied only as a secret; shares are masked,
 * with a QR code from Rust and sensitive copy; both inputs are secret
 * fields, emptied once read; a lock clears every share and secret.
 */
@RunWith(AndroidJUnit4::class)
class ShamirScreenTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val secret = "correct horse battery staple"
    private val shares = listOf("dern-share:first", "dern-share:second", "dern-share:third")
    private var protection by mutableStateOf(WindowProtection())

    /** What the fake Rust received, and how it answers. */
    private inner class FakeRecoveryShares : RecoveryShares {
        val splitInputs = mutableListOf<String>()
        val splitArguments = mutableListOf<Pair<Int, Int>>()
        val pastedInputs = mutableListOf<String>()
        val qrRequests = mutableListOf<String>()
        val receivedInputs = mutableListOf<SecretInput>()
        var recoverFailure: DernFailure? = null

        override suspend fun split(secret: SecretInput, threshold: Int, total: Int): SplitShares {
            receivedInputs += secret
            splitInputs += secret.use { String(it) }
            splitArguments += threshold to total
            return SplitShares(
                threshold = threshold,
                total = total,
                fingerprint = "1d713088bea5fa5b",
                shares = shares.take(total).mapIndexed { index, encoded -> RecoveryShare(index + 1, encoded) },
            )
        }

        override suspend fun recover(pasted: SecretInput): RecoveredSecret {
            receivedInputs += pasted
            pastedInputs += pasted.use { String(it) }
            recoverFailure?.let { throw it }
            return RecoveredSecret(secret, threshold = 2, sharesUsed = 2)
        }

        override suspend fun qrMatrix(share: String): QrMatrix {
            qrRequests += share
            return QrMatrix(21, BooleanArray(21 * 21) { it % 3 == 0 })
        }
    }

    /** Records every copy; Rust's policy is not under test here. */
    private class FakeClipboard : SensitiveClipboard {
        val secretCopies = mutableListOf<Pair<SecretCopyKind, String>>()
        val publicCopies = mutableListOf<String>()
        override val expiry: StateFlow<Long?> = MutableStateFlow(null)
        override suspend fun copyField(vault: String, item: String, field: String) = error("no item fields here")
        override suspend fun copySecret(kind: SecretCopyKind, value: String) {
            secretCopies += kind to value
        }
        override suspend fun copyPublic(value: String) {
            publicCopies += value
        }
        override suspend fun clearNow() {}
        override suspend fun refresh() {}
    }

    private val rust = FakeRecoveryShares()
    private val clipboard = FakeClipboard()
    private val store = ViewModelStore()
    private lateinit var viewModel: ShamirViewModel

    @Before
    fun setUp() {
        // The QR dialog window hides other apps' overlays, which needs the
        // permission core/ui's manifest declares; Robolectric grants nothing.
        shadowOf(ApplicationProvider.getApplicationContext<Application>())
            .grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
        viewModel = ViewModelProvider.create(
            store = store,
            factory = viewModelFactory { initializer { ShamirViewModel(rust, clipboard) } },
        )[ShamirViewModel::class]
        compose.setContent {
            DernTheme {
                CompositionLocalProvider(LocalWindowProtection provides protection) {
                    ShamirScreen(viewModel)
                }
            }
        }
        compose.waitForIdle()
    }

    /** Every Dern secret field of every window. */
    private fun secretEditTexts(): List<DernSecretEditText> {
        val found = mutableListOf<DernSecretEditText>()
        fun walk(view: View) {
            if (view is DernSecretEditText) found += view
            if (view is ViewGroup) for (index in 0 until view.childCount) walk(view.getChildAt(index))
        }
        compose.runOnUiThread { rootViews().forEach(::walk) }
        return found
    }

    @Suppress("UNCHECKED_CAST")
    private fun rootViews(): List<View> {
        val global = Class.forName("android.view.WindowManagerGlobal")
        val instance = global.getMethod("getInstance").invoke(null)
        val field = global.getDeclaredField("mViews").apply { isAccessible = true }
        return (field.get(instance) as List<View>).toList()
    }

    /** The secret to split and the pasted shares, in screen order. */
    private fun fields(): Pair<DernSecretEditText, DernSecretEditText> {
        val (toSplit, pasted) = secretEditTexts()
        return toSplit to pasted
    }

    private fun typeInto(field: DernSecretEditText, text: String) {
        compose.runOnUiThread { field.onCreateInputConnection(EditorInfo())!!.commitText(text, 1) }
        compose.waitForIdle()
    }

    private fun click(text: String) {
        compose.onNodeWithText(text).performScrollTo().performClick()
        compose.waitForIdle()
    }

    private fun clickIcon(description: String) {
        compose.onNodeWithContentDescription(description).performScrollTo().performClick()
        compose.waitForIdle()
    }

    private fun recover() {
        typeInto(fields().second, shares.take(2).joinToString("\n"))
        click(RECOVER_LABEL)
    }

    private fun split() {
        typeInto(fields().first, secret)
        click("Split into 3 shares")
    }

    @Test
    fun bothInputsAreSecretFieldsTheKeyboardCannotLearnFrom() {
        val (toSplit, pasted) = fields()
        assertEquals(SecretFieldMode.Masked, toSplit.mode)
        assertEquals(secretInputType(SecretFieldMode.Masked), toSplit.inputType)
        assertEquals(SecretFieldMode.Multiline, pasted.mode)
        assertEquals(secretInputType(SecretFieldMode.Multiline), pasted.inputType)
        for (field in listOf(toSplit, pasted)) {
            val info = EditorInfo()
            compose.runOnUiThread { field.onCreateInputConnection(info) }
            assertEquals(SECRET_IME_FLAGS, info.imeOptions and SECRET_IME_FLAGS)
        }
    }

    @Test
    fun theRecoveredSecretIsMaskedUntilRevealedAndCopiedSensitively() {
        recover()

        assertEquals(listOf("dern-share:first\ndern-share:second"), rust.pastedInputs)
        assertTrue("the pasted shares are wiped", rust.receivedInputs.all { it.isWiped })
        assertEquals("the field is emptied once read", 0, fields().second.text.length)
        compose.onAllNodesWithText(secret).assertCountEquals(0)
        compose.onNodeWithText("Recovered from 2 shares, all checked (the split needs 2)").assertExists()

        clickIcon("Copy")
        assertEquals(listOf(SecretCopyKind.SHAMIR_SHARE to secret), clipboard.secretCopies)
        assertTrue(clipboard.publicCopies.isEmpty())
        compose.onAllNodesWithText(secret).assertCountEquals(0)

        clickIcon("Reveal")
        compose.onNodeWithText(secret).assertExists()
        clickIcon("Hide")
        compose.onAllNodesWithText(secret).assertCountEquals(0)
    }

    @Test
    fun aLockMasksTheRevealedSecretAgain() {
        recover()
        clickIcon("Reveal")
        compose.onNodeWithText(secret).assertExists()

        protection = protection.copy(lockEpoch = protection.lockEpoch + 1)
        compose.waitForIdle()

        compose.onAllNodesWithText(secret).assertCountEquals(0)
    }

    @Test
    fun sharesAreMaskedWithARustQrCodeAndSensitiveCopy() {
        split()

        assertEquals(listOf(secret), rust.splitInputs)
        assertEquals(listOf(2 to 3), rust.splitArguments)
        assertTrue("the typed secret is wiped", rust.receivedInputs.all { it.isWiped })
        assertEquals("the field is emptied once read", 0, fields().first.text.length)
        compose.onNodeWithText("Share 2 of 3").assertExists()
        for (share in shares) compose.onAllNodesWithText(share).assertCountEquals(0)
        compose.onAllNodesWithText(SECRET_MASK).assertCountEquals(3)

        compose.onAllNodesWithContentDescription("Copy")[1].performScrollTo().performClick()
        compose.waitForIdle()
        assertEquals(listOf(SecretCopyKind.SHAMIR_SHARE to shares[1]), clipboard.secretCopies)

        compose.onNodeWithContentDescription("Show QR code of share 1").performScrollTo().performClick()
        compose.waitForIdle()
        assertEquals(listOf(shares[0]), rust.qrRequests)
        compose.onNodeWithContentDescription("QR code of share 1").assertExists()
        for (share in shares) compose.onAllNodesWithText(share).assertCountEquals(0)
        compose.onNodeWithText("Close").performClick()
        compose.waitForIdle()
        compose.onAllNodes(hasContentDescription("QR code of share 1")).assertCountEquals(0)
    }

    @Test
    fun theThresholdNeverExceedsTheTotalAndBothStayWithinRustsLimits() {
        compose.onNodeWithContentDescription("Decrease Shares in total").performScrollTo().performClick()
        compose.waitForIdle()
        assertEquals(2, viewModel.state.value.total)
        assertEquals(2, viewModel.state.value.threshold)
        repeat(20) { viewModel.setThreshold(viewModel.state.value.threshold + 1) }
        assertEquals(MAXIMUM_SHARES, viewModel.state.value.threshold)
        assertEquals(MAXIMUM_SHARES, viewModel.state.value.total)
        viewModel.setTotal(3)
        assertEquals(3, viewModel.state.value.threshold)
        viewModel.setTotal(0)
        assertEquals(MINIMUM_SHARES, viewModel.state.value.total)
    }

    @Test
    fun aResultRefusedAfterALockShowsTheLockedTextAndNoSecret() {
        rust.recoverFailure = DernFailure.Locked()
        recover()

        compose.onNodeWithText("Dern is locked.").assertExists()
        assertNull(viewModel.state.value.recovered)
        compose.onAllNodesWithText(SECRET_MASK).assertCountEquals(0)
        assertTrue(rust.receivedInputs.all { it.isWiped })
    }

    @Test
    fun endingTheSessionDropsEveryShareAndSecret() {
        split()
        recover()
        assertTrue(viewModel.state.value.split != null && viewModel.state.value.recovered != null)

        // A lock ends the session, which clears its ViewModel stores.
        compose.runOnUiThread { store.clear() }
        shadowOf(Looper.getMainLooper()).idle()

        assertNull(viewModel.state.value.split)
        assertNull(viewModel.state.value.recovered)
        assertFalse(viewModel.state.value.toString().contains("dern-share"))
    }

    @Test
    fun noShareOrSecretReachesToString() {
        split()
        recover()
        val text = viewModel.state.value.toString()
        assertFalse(text, text.contains(secret))
        assertFalse(text, shares.any(text::contains))
    }

}
