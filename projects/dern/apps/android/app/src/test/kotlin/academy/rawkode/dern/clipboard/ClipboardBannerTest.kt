package academy.rawkode.dern.clipboard

import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.core.TotpCode
import academy.rawkode.dern.data.CopiedClip
import academy.rawkode.dern.data.ItemReference
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.root.DernRoot
import academy.rawkode.dern.root.Root
import academy.rawkode.dern.root.RootUiState
import academy.rawkode.dern.root.SessionHolder
import academy.rawkode.dern.root.TestRootApplication
import academy.rawkode.dern.ui.secure.SessionActivity
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config

/** The panel after a copy: Rust's TTL, clearing at once, the expiry at zero, and the code that comes next. */
@RunWith(AndroidJUnit4::class)
@Config(application = TestRootApplication::class)
class ClipboardBannerTest {
    @get:Rule
    val compose = createComposeRule()

    private var now = 1_000_000L

    /** A clipboard whose expiry is what Rust returned. */
    private class FakeClipboard : SensitiveClipboard {
        val deadline = MutableStateFlow<Long?>(null)
        val calls = mutableListOf<String>()
        override val expiry: StateFlow<Long?> = deadline
        override val copied = MutableStateFlow<CopiedClip?>(null)
        override fun describe(clip: CopiedClip) {
            copied.value = clip
        }

        override suspend fun copyField(vault: String, item: String, field: String) {}
        override suspend fun copySecret(kind: SecretCopyKind, value: String) {
            calls += "$kind:$value"
        }

        override suspend fun copyPublic(value: String) {}
        override suspend fun clearNow() {
            calls += "clearNow"
            deadline.value = null
        }

        override suspend fun refresh() {
            calls += "refresh"
            deadline.value = null
        }
    }

    private fun showShell(clipboard: FakeClipboard) {
        compose.setContent {
            DernRoot(
                state = RootUiState(Root.Unlocked(SessionHolder(0, "did:plc:first")), 0),
                lockEpoch = 0,
                windowShielded = false,
                captureAllowed = false,
                sessionActivity = SessionActivity.None,
                onLock = {},
                clipboardBanner = {
                    SensitiveClipboardBanner(clipboard, totpCode = { TotpCode("482913", 30u, 18u) }) { now }
                },
            )
        }
    }

    @Test
    fun theUnlockedShellShowsRustsTtl() {
        val clipboard = FakeClipboard()
        showShell(clipboard)
        compose.onNodeWithTag(CLIPBOARD_BANNER_TAG).assertDoesNotExist()

        // Rust answered a copy with 30 s left.
        clipboard.deadline.value = now + 30_000L
        compose.waitForIdle()

        compose.onNodeWithText(clipboardCountdownText(30)).assertExists()
    }

    @Test
    fun clearingWipesTheClip() {
        val clipboard = FakeClipboard()
        clipboard.deadline.value = now + 30_000L
        showShell(clipboard)

        compose.onNodeWithText(clipboardCountdownText(30)).performClick()
        compose.waitForIdle()

        assertEquals(listOf("clearNow"), clipboard.calls)
        compose.onNodeWithTag(CLIPBOARD_BANNER_TAG).assertDoesNotExist()
    }

    @Test
    fun aCopiedPasswordOffersTheItemsCodeNext() {
        val clipboard = FakeClipboard()
        clipboard.deadline.value = now + 30_000L
        clipboard.describe(CopiedClip("Password", ItemReference("vault", "item")))
        compose.mainClock.autoAdvance = false
        showShell(clipboard)
        repeat(3) { compose.mainClock.advanceTimeByFrame() }

        compose.onNodeWithText(copiedText("Password")).assertExists()
        compose.onNodeWithText("482 913").assertExists()
        compose.onNodeWithText(COPY_CODE_LABEL).performClick()
        repeat(3) { compose.mainClock.advanceTimeByFrame() }

        assertEquals(listOf("TOTP_CODE:482913"), clipboard.calls)
        compose.onNodeWithText(copiedText("Code")).assertExists()
        compose.onNodeWithText("482 913").assertDoesNotExist()
    }

    @Test
    fun theCountdownFollowsTheClockAndAsksRustAtZero() {
        val clipboard = FakeClipboard()
        clipboard.deadline.value = now + 30_000L
        compose.mainClock.autoAdvance = false
        showShell(clipboard)
        compose.mainClock.advanceTimeByFrame()
        compose.onNodeWithText(clipboardCountdownText(30)).assertExists()

        now += 12_000L
        compose.mainClock.advanceTimeBy(1_000L)
        compose.onNodeWithText(clipboardCountdownText(18)).assertExists()

        now += 18_000L
        compose.mainClock.advanceTimeBy(1_000L)
        compose.mainClock.advanceTimeByFrame()

        assertEquals(listOf("refresh"), clipboard.calls)
        compose.onNodeWithTag(CLIPBOARD_BANNER_TAG).assertDoesNotExist()
    }

    @Test
    fun secondsRoundUpAndNeverGoNegative() {
        assertEquals(30L, secondsUntil(30_000L, 0L))
        assertEquals(30L, secondsUntil(29_001L, 0L))
        assertEquals(1L, secondsUntil(1L, 0L))
        assertEquals(0L, secondsUntil(0L, 5L))
    }
}
