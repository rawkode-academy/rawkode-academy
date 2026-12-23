package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.CustomFieldEntry
import academy.rawkode.dern.core.CustomSectionEntry
import academy.rawkode.dern.core.ItemField
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.ui.secure.LocalSessionActivity
import academy.rawkode.dern.ui.secure.LocalWindowProtection
import academy.rawkode.dern.ui.secure.SessionActivity
import academy.rawkode.dern.ui.secure.WindowProtection
import academy.rawkode.dern.ui.text.COPY_LABEL
import academy.rawkode.dern.ui.text.DernSecretEditText
import academy.rawkode.dern.ui.text.SECRET_MASK
import academy.rawkode.dern.ui.theme.DernTheme
import android.Manifest
import android.app.Application
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.lifecycle.Lifecycle
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/**
 * The item detail in a real Compose tree: nothing selectable, secrets
 * masked with password semantics until revealed, reveal reset when the
 * app stops and on lock, copies routed by kind, and an attachment saved
 * only after a confirmation.
 */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(AndroidJUnit4::class)
@Config(sdk = [35])
class ItemDetailScreenTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val fakes = FakeItemDetail()
    private val lockEpoch = mutableLongStateOf(0L)
    private lateinit var viewModel: ItemDetailViewModel

    @Before
    fun setUp() {
        // The Dern dialogs and sheets hide other apps' overlays; the merged
        // manifest declares the permission, and Robolectric grants nothing.
        shadowOf(ApplicationProvider.getApplicationContext<Application>())
            .grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
        Dispatchers.setMain(UnconfinedTestDispatcher())
        viewModel = ItemDetailViewModel(fakes.dependencies, VAULT, "forge")
        viewModel.reload()
        viewModel.onStart()
        compose.setContent {
            DernTheme {
                CompositionLocalProvider(
                    LocalWindowProtection provides WindowProtection(lockEpoch = lockEpoch.longValue),
                    LocalSessionActivity provides SessionActivity.None,
                ) {
                    val state by viewModel.state.collectAsState()
                    ItemDetailScreen(state = state, actions = viewModel, onEdit = {})
                }
            }
        }
        compose.waitForIdle()
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    /** Every window's root view: the activity's and each dialog's or sheet's. */
    @Suppress("UNCHECKED_CAST")
    private fun rootViews(): List<View> {
        val global = Class.forName("android.view.WindowManagerGlobal")
        val instance = global.getMethod("getInstance").invoke(null)
        val field = global.getDeclaredField("mViews").apply { isAccessible = true }
        return (field.get(instance) as List<View>).toList()
    }

    private fun assertNothingIsSelectable() {
        compose.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsActions.CopyText)).assertCountEquals(0)
    }

    private fun assertNoSecretIsShown() {
        for (secret in listOf(PASSWORD, RECOVERY_CODE, TOTP_SECRET, NOTES)) {
            compose.onAllNodes(hasText(secret, substring = true)).assertCountEquals(0)
        }
    }

    /** The Reveal button of the first masked value: the password's. */
    private fun revealPassword() {
        compose.onAllNodesWithContentDescription("Reveal").onFirst().performScrollTo().performClick()
        compose.waitForIdle()
        compose.onNodeWithText(PASSWORD).assertExists()
    }

    @Test
    fun theSemanticsTreeHasNoSelectableTextAndNoSecretInClear() {
        compose.onNodeWithText("alice").assertExists()
        assertNoSecretIsShown()
        assertNothingIsSelectable()
        // password, recovery email, notes and recovery code are masked, with password semantics.
        compose.onAllNodesWithText(SECRET_MASK).assertCountEquals(4)
        compose.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsProperties.Password)).assertCountEquals(4)
        // The TOTP secret is never shown: its live code is.
        compose.onAllNodesWithText("123 456").assertCountEquals(2)

        revealPassword()
        assertNothingIsSelectable()
    }

    @Test
    fun revealResetsWhenTheAppStops() {
        revealPassword()

        compose.activityRule.scenario.moveToState(Lifecycle.State.CREATED)
        compose.activityRule.scenario.moveToState(Lifecycle.State.RESUMED)
        compose.waitForIdle()

        assertNoSecretIsShown()
    }

    @Test
    fun revealResetsOnLock() {
        revealPassword()

        lockEpoch.longValue += 1
        compose.waitForIdle()

        assertNoSecretIsShown()
    }

    @Test
    fun aLockEmptiesTheScreen() {
        fakes.lock.lock()
        compose.waitForIdle()

        compose.onAllNodes(hasText("alice")).assertCountEquals(0)
        compose.onAllNodesWithText(SECRET_MASK).assertCountEquals(0)
    }

    @Test
    fun copiesAreSensitiveForSecretsAndTotpAndPublicForUrls() {
        compose.onAllNodesWithContentDescription(COPY_LABEL).onFirst().performScrollTo().performClick()
        compose.onAllNodesWithContentDescription(COPY_LABEL)[1].performScrollTo().performClick()
        compose.onAllNodesWithContentDescription(ItemDetailTexts.COPY_CODE).onFirst().performScrollTo().performClick()
        compose.onNodeWithContentDescription(ItemDetailTexts.COPY_ADDRESS).performScrollTo().performClick()
        compose.onAllNodesWithContentDescription(COPY_LABEL)[3].performScrollTo().performClick()
        compose.waitForIdle()

        assertEquals(
            listOf(
                "field:username",
                "field:password",
                "secret:${SecretCopyKind.TOTP_CODE}:123456",
                "public:https://forge.example",
                "section:0:0:Extra:Recovery code",
            ),
            fakes.clipboard.copies,
        )
    }

    @Test
    fun theRotationWarningShowsWhenTheItemNeedsRotation() {
        compose.onAllNodesWithText(ItemDetailTexts.ROTATION_WARNING).assertCountEquals(0)
        fakes.source.detail = loginDetail(needsRotation = true)
        compose.runOnUiThread { viewModel.reload() }
        compose.waitForIdle()

        compose.onNodeWithText(ItemDetailTexts.ROTATION_WARNING).assertExists()
    }

    @Test
    fun anUnusableSshKeyIsFlaggedAndReplacedAfterTheConfirmation() {
        compose.onAllNodesWithText(ItemDetailTexts.UNUSABLE_SSH_KEY).assertCountEquals(0)
        fakes.source.detail = sshKeyDetail()
        fakes.source.sshKeyCheck = academy.rawkode.dern.core.SshKeyCheck.NOT_A_KEYPAIR
        compose.runOnUiThread { viewModel.reload() }
        compose.waitForIdle()

        compose.onNodeWithText(ItemDetailTexts.UNUSABLE_SSH_KEY).assertExists()
        compose.onNodeWithText(ItemDetailTexts.NEW_SSH_KEY).performClick()
        compose.waitForIdle()
        compose.onNodeWithText(ItemDetailTexts.NEW_SSH_KEY_TITLE).assertExists()
        assertTrue(fakes.source.saved.isEmpty())

        compose.onNodeWithText(ItemDetailTexts.GENERATE).performClick()
        compose.waitForIdle()

        assertEquals(1, fakes.source.saved.size)
        compose.onAllNodesWithText(ItemDetailTexts.UNUSABLE_SSH_KEY).assertCountEquals(0)
    }

    @Test
    fun secondaryFieldsAndNotesComeUnderMore() {
        fun top(text: String) = compose.onNodeWithText(text).fetchSemanticsNode().positionInRoot.y

        assertTrue(top("Password") < top(ItemDetailTexts.MORE_FIELDS))
        assertTrue(top(ItemDetailTexts.MORE_FIELDS) < top("Recovery email"))
        assertTrue(top("Recovery email") < top(ItemDetailTexts.NOTES))
    }

    @Test
    fun aCardShowsOnlyTheEndOfItsNumberUntilRevealed() {
        fakes.source.detail = loginDetail(
            kind = "#CreditCard",
            fields = listOf(
                ItemField("number", CARD_NUMBER, false),
                ItemField("cvc", "737", false),
                ItemField("holder", "Alice Example", false),
                ItemField("pin", "8264", false),
            ),
        )
        viewModel.reload()
        compose.waitForIdle()

        // The PIN is what a till asks for: it is not under "More", and it is masked.
        compose.onNodeWithText("PIN").assertExists()
        compose.onAllNodesWithText("8264").assertCountEquals(0)
        compose.onNodeWithText("•••• •••• •••• 1111").assertExists()
        compose.onAllNodesWithText(CARD_NUMBER).assertCountEquals(0)
        compose.onAllNodesWithText("737").assertCountEquals(0)

        compose.onNodeWithText("CVC").performScrollTo().performClick()
        assertEquals(listOf("field:cvc"), fakes.clipboard.copies)

        compose.onAllNodesWithContentDescription("Reveal").onFirst().performScrollTo().performClick()
        compose.onNodeWithText(CARD_NUMBER).assertExists()
        compose.onNodeWithText("737").assertExists()

        lockEpoch.longValue += 1
        compose.waitForIdle()
        compose.onAllNodesWithText(CARD_NUMBER).assertCountEquals(0)
        assertNothingIsSelectable()
    }

    @Test
    fun anAttachmentIsSavedOnlyAfterTheUserConfirmsTheUnencryptedCopy() {
        compose.onNodeWithContentDescription(ItemDetailTexts.SAVE_TO_FILE).performScrollTo().performClick()
        compose.waitForIdle()

        compose.onNodeWithText(ItemDetailTexts.DOWNLOAD_TITLE).assertExists()
        assertTrue(fakes.documents.steps.isEmpty())

        compose.onNodeWithText(ItemDetailTexts.SAVE).performClick()
        compose.waitForIdle()

        assertEquals(listOf("pickForCreate", "write"), fakes.documents.steps)
        assertTrue("the picker is hinted to local storage", fakes.documents.created!!.third)
    }

    @Test
    fun theHistoryShowsOnlyThatASecretChanged() {
        fakes.source.diff = listOf(
            academy.rawkode.dern.core.ItemVersionDiffEntry("password", "changed", "old", PASSWORD, secret = true),
        )
        compose.onNodeWithContentDescription(ItemDetailTexts.MORE).performClick()
        compose.onNodeWithText(ItemDetailTexts.HISTORY).performClick()
        compose.waitForIdle()
        compose.onNodeWithText(ItemSheetTexts.versionTitle(viewModel.state.value.history!!.versions.first()))
            .performClick()
        compose.waitForIdle()

        compose.onNodeWithText("Password: $CONCEALED_CHANGE").assertExists()
        compose.onAllNodes(hasText(PASSWORD, substring = true)).assertCountEquals(0)
        assertNothingIsSelectable()
    }

    @Test
    fun theAttachmentTextIsASecretFieldTheKeyboardDoesNotLearn() {
        compose.onNodeWithContentDescription(ItemDetailTexts.MORE).performClick()
        compose.onNodeWithText(ItemDetailTexts.ADD_ATTACHMENT).performClick()
        compose.waitForIdle()

        val fields = mutableListOf<DernSecretEditText>()
        fun walk(view: View) {
            if (view is DernSecretEditText) fields += view
            if (view is ViewGroup) for (index in 0 until view.childCount) walk(view.getChildAt(index))
        }
        compose.runOnUiThread { rootViews().forEach(::walk) }
        val field = fields.single()
        val info = EditorInfo().also { field.onCreateInputConnection(it) }
        assertTrue(info.imeOptions and EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING != 0)
        assertTrue(!field.isSaveEnabled)
    }

    @Test
    fun aDescriptiveCustomFieldIsShown() {
        fakes.source.detail = loginDetail().copy(
            sections = listOf(
                CustomSectionEntry(
                    "Extra",
                    listOf(
                        CustomFieldEntry("Set up on", "2026-01-02", "date"),
                        CustomFieldEntry("Recovery code", RECOVERY_CODE, "concealed"),
                    ),
                ),
            ),
        )
        viewModel.reload()
        compose.waitForIdle()

        compose.onNodeWithText("2026-01-02").performScrollTo().assertExists()
        assertNoSecretIsShown()
        assertNothingIsSelectable()
    }
}
