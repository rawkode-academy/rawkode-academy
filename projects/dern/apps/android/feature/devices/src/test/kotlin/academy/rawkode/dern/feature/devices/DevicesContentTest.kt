package academy.rawkode.dern.feature.devices

import academy.rawkode.dern.core.RevokePreview
import academy.rawkode.dern.ui.secure.LocalWindowProtection
import academy.rawkode.dern.ui.secure.WindowProtection
import academy.rawkode.dern.ui.text.DernSecretEditText
import academy.rawkode.dern.ui.theme.DernTheme
import android.Manifest
import android.app.Application
import android.view.View
import android.view.ViewGroup
import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf

/**
 * The Devices & Sync screen: the pairing ticket is masked and copied only
 * through the copy action, the QR code never repeats it, the revoke dialog
 * shows the cascade and offers no revoke when it would take this device,
 * and the screen's destructive buttons only ask.
 */
@RunWith(AndroidJUnit4::class)
class DevicesContentTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val backend = FakeDevicesBackend()
    private val ticket = "dernpair:the-pairing-secret"
    private val calls = mutableListOf<String>()

    private val actions = DevicesActions(
        copyTicket = { calls += "copyTicket" },
        confirm = { calls += "confirm" },
        dismissConfirmation = { calls += "dismissConfirmation" },
        requestRotateVaultKey = { calls += "requestRotateVaultKey" },
        requestRevokeDevice = { calls += "requestRevokeDevice:${it.id}" },
        approveNewDevice = { calls += "approveNewDevice" },
        rejectNewDevice = { calls += "rejectNewDevice" },
        continueAddDevice = { calls += "continueAddDevice:$it" },
    )

    @Before
    fun grantOverlayHiding() {
        // Dern dialogs hide other apps' overlays, which needs core/ui's permission.
        shadowOf(ApplicationProvider.getApplicationContext<Application>())
            .grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
    }

    private fun show(state: DevicesUiState) {
        compose.setContent {
            DernTheme {
                CompositionLocalProvider(LocalWindowProtection provides WindowProtection()) {
                    DevicesContent(state, actions)
                }
            }
        }
        compose.waitForIdle()
    }

    private fun scrollTo(tag: String) {
        compose.onNodeWithTag(DevicesTags.SCREEN).performScrollToNode(hasTestTag(tag))
    }

    @Test
    fun theTicketIsMaskedItsQrCodeNamesNoPayloadAndCopyGoesThroughTheAction() {
        show(DevicesUiState(sponsor = SponsorUi(SponsorPhase.WaitingForPeer, ticket = ticket, qr = backend.qr)))
        scrollTo(DevicesTags.SPONSOR_PANEL)
        compose.onNodeWithTag(DevicesTags.PAIRING_QR).assertExistsWithDescription(PAIRING_QR_DESCRIPTION)
        compose.onAllNodesWithText(ticket, substring = true).assertCountEquals(0)
        compose.onNodeWithContentDescription("Copy").performClick()
        assertEquals(listOf("copyTicket"), calls)
    }

    @Test
    fun withoutAQrCodeTheTicketAndCopyRemain() {
        show(DevicesUiState(sponsor = SponsorUi(SponsorPhase.WaitingForPeer, ticket = ticket, qr = null)))
        scrollTo(DevicesTags.SPONSOR_PANEL)
        compose.onAllNodesWithText(PAIRING_QR_DESCRIPTION).assertCountEquals(0)
        compose.onNodeWithText("Use the ticket below on the new device.").assertExists()
        compose.onNodeWithContentDescription("Copy").performClick()
        assertEquals(listOf("copyTicket"), calls)
    }

    @Test
    fun thePairingCodeIsShownWithApproveAndReject() {
        show(
            DevicesUiState(
                sponsor = SponsorUi(SponsorPhase.AwaitingApproval, peerName = "Laptop", peerKind = "full", code = "314159"),
            ),
        )
        scrollTo(DevicesTags.SPONSOR_PANEL)
        compose.onNodeWithTag(DevicesTags.PAIRING_CODE).assertExistsWithText("314159")
        compose.onNodeWithText("Codes match, approve").performClick()
        compose.onNodeWithText("Reject").performClick()
        assertEquals(listOf("approveNewDevice", "rejectNewDevice"), calls)
    }

    @Test
    fun theRevokeDialogShowsTheCascade() {
        val target = backend.devices[1]
        val dependent = device("device-3", "Build server")
        show(
            DevicesUiState(
                devices = backend.devices,
                confirmation = Confirmation.RevokeDevice(target, RevokePreview(target.id, target.name, listOf(dependent), false)),
            ),
        )
        compose.onNodeWithText("Build server (full)").assertExists()
        compose.onNodeWithText("Revoke device").performClick()
        assertEquals(listOf("confirm"), calls)
    }

    @Test
    fun aRevocationThatWouldTakeThisDeviceOffersNoRevoke() {
        val target = backend.devices[1]
        show(
            DevicesUiState(
                devices = backend.devices,
                confirmation = Confirmation.RevokeDevice(target, RevokePreview(target.id, target.name, emptyList(), true)),
            ),
        )
        compose.onNode(hasText("would revoke this device too", substring = true)).assertExists()
        compose.onAllNodesWithText("Revoke device").assertCountEquals(0)
    }

    @Test
    fun theScreensDestructiveButtonsOnlyAsk() {
        val vault = VaultChoice("at:space/vault-1", "Personal")
        show(DevicesUiState(devices = backend.devices, vaults = listOf(vault), selectedVault = vault))
        compose.onNodeWithText("Revoke").performClick()
        compose.onNodeWithTag(DevicesTags.SCREEN).performScrollToNode(hasText("Rotate key"))
        compose.onNodeWithText("Rotate key").performClick()
        assertEquals(listOf("requestRevokeDevice:device-2", "requestRotateVaultKey"), calls)
    }

    @Test
    fun aConfirmationDialogRunsOnlyOnConfirm() {
        val vault = VaultChoice("at:space/vault-1", "Personal")
        show(DevicesUiState(confirmation = Confirmation.RotateVaultKey(vault)))
        compose.onNodeWithText("Cancel").performClick()
        compose.onNodeWithText("Rotate").performClick()
        assertEquals(listOf("dismissConfirmation", "confirm"), calls)
    }

    @Test
    fun thePastedTicketFieldKeepsTheKeyboardFromLearning() {
        show(DevicesUiState(addDeviceDialogOpen = true))
        var fields = 0
        fun walk(view: View) {
            if (view is DernSecretEditText) fields++
            if (view is ViewGroup) for (index in 0 until view.childCount) walk(view.getChildAt(index))
        }
        compose.runOnUiThread { rootViews().forEach(::walk) }
        assertEquals("the ticket field is a no-learning field", 1, fields)
        compose.onNodeWithText("Show QR code").performClick()
        assertTrue(calls.single() == "continueAddDevice:null")
    }

    @Suppress("UNCHECKED_CAST")
    private fun rootViews(): List<View> {
        val global = Class.forName("android.view.WindowManagerGlobal")
        val instance = global.getMethod("getInstance").invoke(null)
        val field = global.getDeclaredField("mViews").apply { isAccessible = true }
        return (field.get(instance) as List<View>).toList()
    }

    private fun androidx.compose.ui.test.SemanticsNodeInteraction.assertExistsWithDescription(description: String) =
        assert(SemanticsMatcher.expectValue(SemanticsProperties.ContentDescription, listOf(description)))

    private fun androidx.compose.ui.test.SemanticsNodeInteraction.assertExistsWithText(text: String) =
        assert(hasText(text))
}
