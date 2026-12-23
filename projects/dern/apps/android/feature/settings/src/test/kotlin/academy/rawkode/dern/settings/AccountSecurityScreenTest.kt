package academy.rawkode.dern.settings

import academy.rawkode.dern.data.AutofillServiceStatus
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.ui.text.DernSecretEditText
import academy.rawkode.dern.ui.theme.DernTheme
import android.Manifest
import android.app.Application
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.lifecycle.Lifecycle
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf

/**
 * The account and security screens as the user drives it: the autofill card
 * reads the system again on every resume, an account switch goes to the
 * shell, the screenshot opt-in asks first and ends with the lock, and a
 * protection change sends the current proof and the new protection.
 */
@RunWith(AndroidJUnit4::class)
class AccountSecurityScreenTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val dependencies = FakeSettingsDependencies()
    private val switched = mutableListOf<String>()
    private var signInAgain = 0
    private var purges = 0

    @Before
    fun grantOverlayHiding() {
        shadowOf(ApplicationProvider.getApplicationContext<Application>())
            .grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
    }

    private fun show(page: AccountSecurityPage) {
        compose.setContent {
            DernTheme {
                AccountSecurityScreen(
                    dependencies = dependencies,
                    page = page,
                    onSwitchAccount = { switched += it },
                    onSignInAgain = { signInAgain++ },
                    onOpenPurge = { purges++ },
                )
            }
        }
        compose.waitForIdle()
    }

    @Suppress("UNCHECKED_CAST")
    private fun secretFields(): List<DernSecretEditText> {
        val found = mutableListOf<DernSecretEditText>()
        fun walk(view: View) {
            if (view is DernSecretEditText) found += view
            if (view is ViewGroup) for (index in 0 until view.childCount) walk(view.getChildAt(index))
        }
        compose.runOnUiThread {
            val global = Class.forName("android.view.WindowManagerGlobal")
            val instance = global.getMethod("getInstance").invoke(null)
            val field = global.getDeclaredField("mViews").apply { isAccessible = true }
            (field.get(instance) as List<View>).toList().forEach(::walk)
        }
        return found
    }

    private fun type(field: DernSecretEditText, text: String) {
        compose.runOnUiThread { field.onCreateInputConnection(EditorInfo())!!.commitText(text, 1) }
        compose.waitForIdle()
    }

    @Test
    fun theAutofillStatusIsReadAgainOnResume() {
        show(AccountSecurityPage.Autofill)
        compose.onNodeWithTag(AccountSecurityLabels.AUTOFILL_STATUS_TAG).performScrollTo()
            .assertTextEquals(AccountSecurityLabels.AUTOFILL_NOT_ENABLED)

        // The user turns Dern on in Android's settings and comes back.
        dependencies.autofill.status = AutofillServiceStatus(supported = true, enabled = true)
        compose.activityRule.scenario.moveToState(Lifecycle.State.STARTED)
        compose.activityRule.scenario.moveToState(Lifecycle.State.RESUMED)
        compose.waitForIdle()

        compose.onNodeWithTag(AccountSecurityLabels.AUTOFILL_STATUS_TAG).assertTextEquals(AccountSecurityLabels.AUTOFILL_ENABLED)
        assertEquals(2, dependencies.autofill.statusReads)
    }

    @Test
    fun aChromeChannelStillOnItsOwnAutofillGetsAnEnableButton() {
        dependencies.autofill.channels = listOf(
            academy.rawkode.dern.autofill.ChromeChannelStatus(
                "com.chrome.beta",
                "Chrome Beta",
                academy.rawkode.dern.autofill.ChromeThirdPartyMode.DISABLED,
            ),
        )
        show(AccountSecurityPage.Autofill)

        compose.onNodeWithText(AccountSecurityLabels.enableIn("Chrome Beta")).performScrollTo().performClick()

        assertEquals(listOf("com.chrome.beta"), dependencies.autofill.opened)
    }

    @Test
    fun switchingAccountGoesToTheShell() {
        show(AccountSecurityPage.Account)

        compose.onNodeWithText(AccountSecurityLabels.SWITCH).performScrollTo().performClick()

        assertEquals(listOf("did:plc:second"), switched)
    }

    @Test
    fun signInAgainAndTheDangerZoneGoToTheShell() {
        show(AccountSecurityPage.Account)

        compose.onNodeWithText(AccountSecurityLabels.SIGN_IN_AGAIN).performScrollTo().performClick()
        compose.onNodeWithText(AccountSecurityLabels.DELETE_ALL).performScrollTo().performClick()

        assertEquals(1, signInAgain)
        assertEquals(1, purges)
    }

    @Test
    fun screenshotsAreAllowedOnlyAfterTheConfirmationAndUntilTheLock() {
        show(AccountSecurityPage.Locking)
        val toggle = compose.onNodeWithTag(AccountSecurityLabels.SCREENSHOTS_TAG).performScrollTo()

        toggle.performClick()
        compose.onNodeWithText(AccountSecurityLabels.SCREENSHOTS_TITLE).assertExists()
        assertFalse(dependencies.lock.screenCaptureAllowed.value)

        compose.onNodeWithText(AccountSecurityLabels.SCREENSHOTS_CONFIRM).performClick()
        compose.waitForIdle()
        assertTrue(dependencies.lock.screenCaptureAllowed.value)
        toggle.assertIsOn()

        dependencies.lock.lock()
        compose.waitForIdle()
        compose.onNodeWithTag(AccountSecurityLabels.SCREENSHOTS_TAG).assertIsOff()
    }

    @Test
    fun keepingUnlockedInBackgroundIsOffAndTurnsOnOnlyAfterTheProof() {
        show(AccountSecurityPage.Locking)
        val toggle = compose.onNodeWithTag(AccountSecurityLabels.KEEP_UNLOCKED_TAG).performScrollTo()
        toggle.assertIsOff()
        compose.onNodeWithText(AccountSecurityLabels.KEEP_UNLOCKED_OFF).assertExists()

        toggle.performClick()
        compose.waitForIdle()
        assertTrue(dependencies.accountSecurity.graceChanges.isEmpty())

        type(secretFields().single(), "my passphrase")
        compose.onNodeWithText("Continue").performClick()
        compose.waitForIdle()

        assertEquals(listOf<Pair<Boolean, String?>>(true to "my passphrase"), dependencies.accountSecurity.graceChanges)
        compose.onNodeWithTag(AccountSecurityLabels.KEEP_UNLOCKED_TAG).assertIsOn()
        compose.onNodeWithText(AccountSecurityLabels.keepUnlockedOn(300uL)).assertExists()
    }

    @Test
    fun aPassphraseChangeSendsTheCurrentProofAndTheNewPassphrase() {
        show(AccountSecurityPage.Locking)
        compose.onNodeWithText(AccountSecurityLabels.CHANGE_PROTECTION).performScrollTo().performClick()
        compose.waitForIdle()

        val (current, replacement, repeated) = secretFields()
        type(current, "old passphrase")
        type(replacement, "new passphrase")
        type(repeated, "new passphrase")
        compose.onNodeWithText(ChangeProtectionLabels.CONFIRM).performClick()
        compose.waitForIdle()

        assertEquals(listOf<Pair<String?, String>>("old passphrase" to "passphrase:new passphrase"), dependencies.accountSecurity.changes)
        assertEquals("every field was emptied", listOf("", "", ""), listOf(current, replacement, repeated).map { it.text.toString() })
    }

    @Test
    fun twoDifferentPassphrasesChangeNothing() {
        show(AccountSecurityPage.Locking)
        compose.onNodeWithText(AccountSecurityLabels.CHANGE_PROTECTION).performScrollTo().performClick()
        compose.waitForIdle()

        val (current, replacement, repeated) = secretFields()
        type(current, "old passphrase")
        type(replacement, "new passphrase")
        type(repeated, "new passphrasf")
        compose.onNodeWithText(ChangeProtectionLabels.CONFIRM).performClick()
        compose.waitForIdle()

        compose.onNodeWithText(ChangeProtectionLabels.MISMATCH).assertExists()
        assertEquals(emptyList<Pair<String?, String>>(), dependencies.accountSecurity.changes)
    }

    @Test
    fun aDeviceKeyKeyringIsProvenByThePromptNotAField() {
        dependencies.accountSecurity.method = ReauthenticationMethod.DeviceKey
        show(AccountSecurityPage.Locking)
        compose.onNodeWithText(AccountSecurityLabels.CHANGE_PROTECTION).performScrollTo().performClick()
        compose.waitForIdle()

        val (replacement, repeated) = secretFields().also { assertEquals("only the new passphrase fields", 2, it.size) }
        type(replacement, "new passphrase")
        type(repeated, "new passphrase")
        compose.onNodeWithText(ChangeProtectionLabels.CONFIRM).performClick()
        compose.waitForIdle()

        assertEquals(listOf<Pair<String?, String>>(null to "passphrase:new passphrase"), dependencies.accountSecurity.changes)
    }
}
