package academy.rawkode.dern.feature.passkeys

import academy.rawkode.dern.core.PasskeyChoice
import academy.rawkode.dern.core.ReceivedPasskeyStatus
import academy.rawkode.dern.ui.theme.DernTheme
import android.Manifest
import android.app.Application
import android.os.Looper
import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf

/** Sorting received passkeys as a user drives it. */
@RunWith(AndroidJUnit4::class)
class ReceivedPasskeysScreenTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val harness = PasskeysHarness()
    private val transfers = FakeTransfers(
        listOf(
            received(1, listOf("Clients")),
            received(2, listOf("Clients"), hasExtensions = true),
            received(3, status = ReceivedPasskeyStatus.STORED),
            received(4, status = ReceivedPasskeyStatus.BAD_KEY),
        ),
    )
    private val owner = object : ViewModelStoreOwner {
        override val viewModelStore = ViewModelStore()
    }
    private var closed = false

    private fun show() {
        shadowOf(ApplicationProvider.getApplicationContext<Application>())
            .grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
        val model = ViewModelProvider.create(
            owner,
            viewModelFactory { initializer { ReceivedPasskeysViewModel(transfers, harness.service) } },
        )[ReceivedPasskeysViewModel::class]
        compose.setContent { DernTheme { ReceivedPasskeysScreen(model, onClose = { closed = true }) } }
        awaitText("Clients (2)")
    }

    @After
    fun clearStore() = owner.viewModelStore.clear()

    private fun awaitText(text: String) = compose.waitUntil(5_000) {
        shadowOf(Looper.getMainLooper()).idle()
        compose.onAllNodes(hasText(text, substring = true), useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
    }

    private fun scrollTo(text: String) =
        compose.onNodeWithTag(ReceivedPasskeysTags.LIST).performScrollToNode(hasText(text, substring = true))

    @Test
    fun everythingThatArrivedIsShownAndNothingIsSavedWithoutAVault() {
        show()
        compose.onNodeWithText("2 passkeys arrived, and none is saved yet", substring = true).assertExists()
        compose.onNodeWithTag(ReceivedPasskeysTags.SAVE).assertIsNotEnabled()
        for (text in listOf("site1.example", "also unlocks data", "Already in Dern (1)", "In Personal", "Dern can't import (1)", "Its key is damaged")) {
            scrollTo(text)
        }
        assertTrue(transfers.saves.isEmpty())
    }

    @Test
    fun aWholeGroupAndThenOnePasskeyGetTheirVaults() {
        show()
        scrollTo("Choose a vault")
        compose.onNodeWithText("Choose a vault").performClick()
        compose.onNodeWithText("Team").performClick()
        awaitText("Save 2 passkeys")
        scrollTo("site2.example")
        compose.onNodeWithText("site2.example").performClick()
        compose.onNodeWithText("Personal").performClick()
        awaitText("Several vaults")

        compose.onNodeWithTag(ReceivedPasskeysTags.SAVE).performClick()
        awaitText("2 passkeys saved")

        assertEquals(
            listOf(listOf(PasskeyChoice(1u, "at:space/team"), PasskeyChoice(2u, "at:space/personal"))),
            transfers.saves,
        )
    }

    @Test
    fun finishingSaysHowManyAreLeftOut() {
        show()
        compose.onNodeWithTag(ReceivedPasskeysTags.FINISH).performClick()
        awaitText("Leave 3 passkeys out?")
        assertEquals(0, transfers.forgotten)

        compose.onNodeWithText("Leave out").performClick()
        compose.waitUntil(5_000) {
            shadowOf(Looper.getMainLooper()).idle()
            closed
        }
        assertEquals(1, transfers.forgotten)
    }
}
