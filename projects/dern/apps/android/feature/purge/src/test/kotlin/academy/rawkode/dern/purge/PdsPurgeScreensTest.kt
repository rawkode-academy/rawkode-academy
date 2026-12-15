package academy.rawkode.dern.purge

import academy.rawkode.dern.core.PdsPurgeSummary
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.secure.LocalSessionActivity
import academy.rawkode.dern.ui.secure.SessionActivity
import academy.rawkode.dern.ui.text.DernSecretEditText
import academy.rawkode.dern.ui.theme.DernTheme
import android.Manifest
import android.app.Application
import android.text.InputType
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import androidx.activity.ComponentActivity
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf
import java.util.Collections

/**
 * The purge sheet and the summary as the user sees them: the purge button
 * waits for the exact DID and the passphrase, the passphrase is a hardened
 * secret field, closing the signed-out sheet cancels its sign-in, and the
 * summary stays until dismissed.
 */
@RunWith(AndroidJUnit4::class)
class PdsPurgeScreensTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val service = RecordingPurgeService()
    private val holder = PurgeSummaryHolder()

    @Before
    fun grantOverlayHiding() {
        // The Dern dialog windows hide overlays, which needs this permission.
        shadowOf(ApplicationProvider.getApplicationContext<Application>())
            .grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
    }

    private fun show(content: @Composable () -> Unit) {
        compose.setContent {
            DernTheme {
                CompositionLocalProvider(LocalSessionActivity provides SessionActivity.None, content = content)
            }
        }
        compose.waitForIdle()
    }

    private fun passphraseField(): DernSecretEditText {
        val found = mutableListOf<DernSecretEditText>()
        fun walk(view: View) {
            if (view is DernSecretEditText) found += view
            if (view is ViewGroup) for (index in 0 until view.childCount) walk(view.getChildAt(index))
        }
        walk(compose.activity.window.decorView)
        return found.single()
    }

    private fun typePassphrase(text: String) {
        val field = passphraseField()
        compose.runOnUiThread { field.onCreateInputConnection(EditorInfo())!!.commitText(text, 1) }
        compose.waitForIdle()
    }

    @Test
    fun theSignedInPurgeWaitsForTheExactDidAndThePassphrase() {
        val viewModel = PdsPurgeViewModel(PurgeMode.SignedIn, service, holder)
        var closed = 0
        show { PdsPurgeScreen(viewModel, onClose = { closed++ }) }

        compose.onNodeWithText(ACCOUNT_DID).assertExists()
        compose.onNodeWithTag(PurgeTags.PURGE).performScrollTo().assertIsNotEnabled()

        compose.onNodeWithTag(PurgeTags.CONFIRM_DID).performTextInput(ACCOUNT_DID.dropLast(1))
        compose.onNodeWithTag(PurgeTags.PURGE).assertIsNotEnabled()
        compose.onNodeWithTag(PurgeTags.CONFIRM_DID).performTextReplacement(ACCOUNT_DID.uppercase())
        compose.onNodeWithTag(PurgeTags.PURGE).assertIsNotEnabled()
        compose.onNodeWithTag(PurgeTags.CONFIRM_DID).performTextReplacement(ACCOUNT_DID)
        compose.onNodeWithTag(PurgeTags.PURGE).assertIsNotEnabled()

        typePassphrase(CORRECT_PASSPHRASE)
        compose.onNodeWithTag(PurgeTags.PURGE).assertIsEnabled().performClick()
        compose.waitForIdle()

        assertEquals(listOf(ACCOUNT_DID to CORRECT_PASSPHRASE), service.purges)
        assertTrue("the passphrase was wiped", service.inputs.single().isWiped)
        assertEquals("the field is empty", 0, passphraseField().text.length)
        assertEquals(PurgeSummary.of(purgeSummary()), holder.summary.value)
        assertEquals("the page closes after the purge", 1, closed)
    }

    @Test
    fun theReauthenticationPassphraseIsAHardenedSecretField() {
        val viewModel = PdsPurgeViewModel(PurgeMode.SignedIn, service, holder)
        show { PdsPurgeScreen(viewModel, onClose = {}) }

        val field = passphraseField()
        val info = EditorInfo().also { field.onCreateInputConnection(it) }
        assertTrue(info.imeOptions and EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING != 0)
        assertTrue(info.inputType and InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS != 0)
        assertTrue(info.inputType and InputType.TYPE_TEXT_VARIATION_PASSWORD != 0)
        assertEquals(false, field.isSaveEnabled)
    }

    @Test
    fun aDeviceKeyKeyringShowsNoPassphraseField() {
        service.method = ReauthenticationMethod.DeviceKey
        val viewModel = PdsPurgeViewModel(PurgeMode.SignedIn, service, holder)
        show { PdsPurgeScreen(viewModel, onClose = {}) }

        compose.onNodeWithTag(PurgeTags.PASSPHRASE).assertDoesNotExist()
        compose.onNodeWithTag(PurgeTags.CONFIRM_DID).performTextInput(ACCOUNT_DID)
        compose.onNodeWithTag(PurgeTags.PURGE).performScrollTo().assertIsEnabled().performClick()
        compose.waitForIdle()

        assertEquals(listOf(ACCOUNT_DID to null), service.purges)
    }

    @Test
    fun closingTheSignedOutSheetCancelsItsPendingSignIn() {
        val viewModel = PdsPurgeViewModel(PurgeMode.SignedOut, service, holder)
        var open by mutableStateOf(true)
        show {
            if (open) {
                PdsPurgeSheet(
                    viewModel = viewModel,
                    onClose = { open = false },
                    signInCard = { _, _ -> Text("Pending sign-in card") },
                )
            }
        }

        service.browser = CompletableDeferred()
        compose.onNodeWithTag(PurgeTags.HANDLE).performTextInput("alice.example")
        compose.onNodeWithTag(PurgeTags.INSPECT).assertIsEnabled().performClick()
        compose.onNodeWithTag(PurgeTags.CLOSE).performClick()
        compose.waitForIdle()

        compose.onNodeWithTag(PurgeTags.SHEET).assertDoesNotExist()
        assertEquals(1, service.cancelledSignIns.size)
        service.browser?.complete(Unit)
    }

    @Test
    fun theSummaryShowsAfterTheResetUntilDismissed() {
        var epoch by mutableStateOf(3L)
        show {
            Text("Welcome to Dern")
            PurgeSummaryOverlay(holder.summary, lockEpoch = epoch, onDismiss = holder::dismiss)
        }
        compose.onNodeWithTag(PurgeTags.SUMMARY).assertDoesNotExist()

        compose.runOnUiThread { holder.publish(PurgeSummary.of(purgeSummary())) }
        compose.onNodeWithText(SUMMARY_TITLE).assertExists()
        compose.onNodeWithText(summaryText(PurgeSummary.of(purgeSummary()))).assertExists()

        // A later lock never hides it: it holds no secret.
        epoch = 4L
        compose.onNodeWithText(SUMMARY_TITLE).assertExists()

        compose.onNodeWithText("Done").performClick()
        compose.waitForIdle()
        compose.onNodeWithText(SUMMARY_TITLE).assertDoesNotExist()
        assertNull(holder.summary.value)
    }
}

/** A [PurgeService] that answers at once and records what it was asked. */
class RecordingPurgeService : PurgeService {
    override val lockEpoch: StateFlow<Long> = MutableStateFlow(0L)
    var method = ReauthenticationMethod.Passphrase
    val purges: MutableList<Pair<String, String?>> = Collections.synchronizedList(mutableListOf())
    val inputs: MutableList<SecretInput> = Collections.synchronizedList(mutableListOf())
    val cancelledSignIns: MutableList<Unit> = Collections.synchronizedList(mutableListOf())

    override suspend fun reauthenticationMethod() = method
    override suspend fun preview(): PdsPurgeSummary = purgeSummary()
    /** When set, the preview's sign-in waits in the browser until it completes. */
    var browser: CompletableDeferred<Unit>? = null

    override suspend fun previewWithSignIn(handle: String): PdsPurgeSummary {
        browser?.await()
        return purgeSummary()
    }

    override suspend fun purge(confirmDid: String, passphrase: SecretInput?): PdsPurgeSummary {
        passphrase?.let { inputs += it }
        purges += confirmDid to passphrase?.use { String(it) }
        passphrase?.wipe()
        return purgeSummary()
    }

    override suspend fun purgeWithSignIn(handle: String, confirmDid: String): PdsPurgeSummary = purgeSummary()

    override fun cancelPendingSignIn() {
        cancelledSignIns += Unit
    }

    override suspend fun submitSignInCallback(callbackUrl: String) {}
}
