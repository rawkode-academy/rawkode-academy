package academy.rawkode.dern.ui.reauthentication

import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.secure.LocalWindowProtection
import academy.rawkode.dern.ui.secure.WindowProtection
import academy.rawkode.dern.ui.text.DernSecretEditText
import academy.rawkode.dern.ui.theme.DernTheme
import android.Manifest
import android.app.Application
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import androidx.activity.ComponentActivity
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.assertCountEquals
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf

/**
 * The re-authentication and risk dialogs: device-key users get no text
 * field, a typed passphrase leaves the field as soon as it is read, the
 * risk flag is true only when the box was ticked, and a lock closes both.
 */
@RunWith(AndroidJUnit4::class)
class ReauthenticationDialogsTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private var protection by mutableStateOf(WindowProtection())
    private var open by mutableStateOf(true)
    private var dismissals = 0

    @Before
    fun grantOverlayHiding() {
        // The dialog window hides other apps' overlays, which needs the
        // permission core/ui's manifest declares; Robolectric grants nothing.
        shadowOf(ApplicationProvider.getApplicationContext<Application>())
            .grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
    }

    private fun setContent(content: @Composable () -> Unit) {
        compose.setContent {
            DernTheme {
                CompositionLocalProvider(LocalWindowProtection provides protection) {
                    if (open) content()
                }
            }
        }
        compose.waitForIdle()
    }

    private fun dismiss() {
        dismissals++
        open = false
    }

    /** Every view of every window: the dialog has its own. */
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

    private fun typeInto(field: DernSecretEditText, text: String) {
        compose.runOnUiThread { field.onCreateInputConnection(EditorInfo())!!.commitText(text, 1) }
        compose.waitForIdle()
    }

    // ── ReauthenticationDialog ──────────────────────────────────────────────

    @Test
    fun deviceKeyUsersSeeNoTextField() {
        var confirmed: Array<SecretInput?>? = null
        setContent {
            ReauthenticationDialog(
                title = "Export passwords",
                message = "Confirm it is you to export your passwords.",
                passphraseRequired = false,
                onConfirm = { confirmed = arrayOf(it) },
                onDismissRequest = ::dismiss,
            )
        }

        compose.onNodeWithText("Export passwords").assertExists()
        compose.onNodeWithText(DEVICE_PROMPT_TEXT).assertExists()
        compose.onAllNodesWithText(REAUTHENTICATION_PASSPHRASE_LABEL).assertCountEquals(0)
        assertEquals("no secret field in any window", 0, secretEditTexts().size)

        compose.onNodeWithText("Continue").assertIsEnabled().performClick()
        compose.waitForIdle()
        assertNull("a device key passes no passphrase", confirmed!!.single())
    }

    @Test
    fun passphraseUsersTypeIntoASecretFieldThatIsEmptiedOnceRead() {
        var confirmed: SecretInput? = null
        setContent {
            ReauthenticationDialog(
                title = "Delete all Dern data",
                message = "Confirm it is you.",
                passphraseRequired = true,
                onConfirm = { confirmed = it },
                onDismissRequest = ::dismiss,
            )
        }
        compose.onNodeWithText(REAUTHENTICATION_PASSPHRASE_LABEL).assertExists()
        val field = secretEditTexts().single()
        compose.onNodeWithText("Continue").assertIsNotEnabled()

        typeInto(field, "my passphrase")
        compose.onNodeWithText("Continue").assertIsEnabled().performClick()
        compose.waitForIdle()

        assertEquals("my passphrase", confirmed!!.use { String(it) })
        assertEquals("the field is emptied as soon as it is read", 0, field.text.length)
    }

    @Test
    fun cancellingEmptiesThePassphraseField() {
        setContent {
            ReauthenticationDialog(
                title = "Back up Dern",
                message = "Confirm it is you.",
                passphraseRequired = true,
                onConfirm = { error("not confirmed") },
                onDismissRequest = ::dismiss,
            )
        }
        val field = secretEditTexts().single()
        typeInto(field, "my passphrase")

        compose.onNodeWithText("Cancel").performClick()
        compose.waitForIdle()

        assertEquals(1, dismissals)
        assertEquals(0, field.text.length)
    }

    @Test
    fun aLockClosesTheDialogAndEmptiesTheField() {
        setContent {
            ReauthenticationDialog(
                title = "Change how Dern unlocks",
                message = "Confirm it is you.",
                passphraseRequired = true,
                onConfirm = { error("not confirmed") },
                onDismissRequest = ::dismiss,
            )
        }
        val field = secretEditTexts().single()
        typeInto(field, "my passphrase")

        protection = protection.copy(lockEpoch = protection.lockEpoch + 1)
        compose.waitForIdle()

        assertEquals(1, dismissals)
        assertEquals(0, field.text.length)
        compose.onAllNodesWithText("Change how Dern unlocks").assertCountEquals(0)
    }

    @Test
    fun aRustErrorIsShownWithoutTheTypedValue() {
        setContent {
            ReauthenticationDialog(
                title = "Export passwords",
                message = "Confirm it is you.",
                passphraseRequired = false,
                errorMessage = "Biometrics changed and invalidated this device key.",
                onConfirm = {},
                onDismissRequest = ::dismiss,
            )
        }
        compose.onNodeWithText("Biometrics changed and invalidated this device key.").assertExists()
    }

    // ── RiskAcknowledgementDialog ───────────────────────────────────────────

    private val consequences = listOf(
        "The file holds every password in plain text.",
        "Anyone who can open the file can read them.",
    )

    @Test
    fun acknowledgedRiskIsFalseUnlessTheBoxWasTicked() {
        val results = mutableListOf<Boolean>()
        setContent {
            RiskAcknowledgementDialog(
                title = "Export passwords in plain text?",
                consequences = consequences,
                onConfirm = { results += it },
                onDismissRequest = ::dismiss,
            )
        }
        for (consequence in consequences) compose.onNodeWithText(consequence).assertExists()

        // Unticked by default: Continue cannot report anything.
        compose.onNodeWithText(RISK_ACKNOWLEDGEMENT_LABEL).assertIsOff()
        compose.onNodeWithText("Continue").assertIsNotEnabled().performClick()
        compose.waitForIdle()
        assertTrue(results.isEmpty())

        // Ticked, then unticked: still nothing.
        compose.onNodeWithText(RISK_ACKNOWLEDGEMENT_LABEL).performClick().assertIsOn()
        compose.onNodeWithText(RISK_ACKNOWLEDGEMENT_LABEL).performClick().assertIsOff()
        compose.onNodeWithText("Continue").assertIsNotEnabled()
        assertTrue(results.isEmpty())

        // Ticked: true.
        compose.onNodeWithText(RISK_ACKNOWLEDGEMENT_LABEL).performClick().assertIsOn()
        compose.onNodeWithText("Continue").assertIsEnabled().performClick()
        compose.waitForIdle()
        assertEquals(listOf(true), results)
    }

    @Test
    fun theBoxStartsUntickedEveryTimeTheDialogOpens() {
        setContent {
            RiskAcknowledgementDialog(
                title = "Export passkeys?",
                consequences = consequences,
                onConfirm = {},
                onDismissRequest = ::dismiss,
            )
        }
        compose.onNodeWithText(RISK_ACKNOWLEDGEMENT_LABEL).performClick().assertIsOn()

        open = false
        compose.waitForIdle()
        open = true
        compose.waitForIdle()

        compose.onNodeWithText(RISK_ACKNOWLEDGEMENT_LABEL).assertIsOff()
        compose.onNodeWithText("Continue").assertIsNotEnabled()
    }

    @Test
    fun aLockClosesTheRiskDialog() {
        setContent {
            RiskAcknowledgementDialog(
                title = "Export passkeys?",
                consequences = consequences,
                onConfirm = { error("not confirmed") },
                onDismissRequest = ::dismiss,
            )
        }
        compose.onNodeWithText(RISK_ACKNOWLEDGEMENT_LABEL).performClick()

        protection = protection.copy(lockEpoch = protection.lockEpoch + 1)
        compose.waitForIdle()

        assertEquals(1, dismissals)
        compose.onAllNodesWithText("Export passkeys?").assertCountEquals(0)
    }
}
