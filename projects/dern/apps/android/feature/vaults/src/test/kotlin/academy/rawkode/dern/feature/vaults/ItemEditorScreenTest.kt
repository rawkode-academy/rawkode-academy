package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.ui.navigation.LeaveGuards
import academy.rawkode.dern.ui.navigation.LocalLeaveGuards
import academy.rawkode.dern.ui.secure.LocalSessionActivity
import academy.rawkode.dern.ui.secure.LocalWindowProtection
import academy.rawkode.dern.ui.secure.SessionActivity
import academy.rawkode.dern.ui.secure.WindowProtection
import academy.rawkode.dern.ui.text.DernSecretEditText
import academy.rawkode.dern.ui.theme.DernTheme
import android.Manifest
import android.app.Application
import android.text.InputType
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/**
 * The item editor in a real Compose tree: every secret, the notes and
 * every custom value is a `DernSecretEditText` whose keyboard neither
 * suggests nor learns (the IME flag test), no secret reaches the semantics
 * tree, and leaving with changes asks first, whichever way the user leaves.
 */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(AndroidJUnit4::class)
@Config(sdk = [35])
class ItemEditorScreenTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val guards = LeaveGuards()
    private var closes = 0

    @Before
    fun setUp() {
        shadowOf(ApplicationProvider.getApplicationContext<Application>())
            .grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
        Dispatchers.setMain(UnconfinedTestDispatcher())
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun show(fakes: FakeItemEditor = FakeItemEditor(), itemId: String? = "forge"): ItemEditorViewModel {
        val viewModel = ItemEditorViewModel(fakes.dependencies, VAULT, itemId)
        viewModel.load()
        compose.setContent {
            DernTheme {
                CompositionLocalProvider(
                    LocalWindowProtection provides WindowProtection(),
                    LocalSessionActivity provides SessionActivity.None,
                    LocalLeaveGuards provides guards,
                ) {
                    val state by viewModel.state.collectAsState()
                    ItemEditorScreen(state = state, actions = viewModel, onClose = { closes++ })
                }
            }
        }
        compose.waitForIdle()
        return viewModel
    }

    /** The secret fields, from the top of the screen down. */
    private fun secretEditTexts(): List<DernSecretEditText> {
        val found = mutableListOf<DernSecretEditText>()
        fun walk(view: View) {
            if (view is DernSecretEditText) found += view
            if (view is ViewGroup) for (index in 0 until view.childCount) walk(view.getChildAt(index))
        }
        walk(compose.activity.window.decorView)
        return found.sortedBy { field -> IntArray(2).also(field::getLocationInWindow)[1] }
    }

    private fun assertNoLearningAndNoSuggestions(field: DernSecretEditText) {
        val info = EditorInfo()
        field.onCreateInputConnection(info)
        assertTrue(
            "${field.hint}: the keyboard must not learn it",
            info.imeOptions and EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING != 0,
        )
        assertTrue("${field.hint}: no suggestions", info.inputType and InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS != 0)
        assertFalse("${field.hint}: no autocorrect", info.inputType and InputType.TYPE_TEXT_FLAG_AUTO_CORRECT != 0)
    }

    private fun semanticsText(): String = compose.onNodeWithTag(ItemEditorTexts.EDITOR_TAG).fetchSemanticsNode().let { root ->
        buildString {
            fun walk(node: SemanticsNode) {
                node.config.getOrNull(SemanticsProperties.Text)?.forEach { append(it.text).append('\n') }
                node.config.getOrNull(SemanticsProperties.EditableText)?.let { append(it.text).append('\n') }
                node.children.forEach(::walk)
            }
            walk(root)
        }
    }

    @Test
    fun everySecretNotesAndConcealedFieldPassesTheImeFlagTest() {
        show()

        val fields = secretEditTexts()
        val hints = fields.map { it.hint.toString() }
        // password, totp and recoveryEmail (secret by Rust's rules), the two
        // custom values (concealed and totp) and the notes.
        assertEquals(listOf("Password", "One-time code", "Recovery email", "Value", "Value", "Notes"), hints)
        fields.forEach(::assertNoLearningAndNoSuggestions)
        for (secret in listOf(PASSWORD, TOTP_SECRET, RECOVERY_CODE, NOTES)) {
            assertFalse("$secret never reaches the semantics tree", semanticsText().contains(secret))
        }
        assertEquals(PASSWORD, fields.first().text.toString())
    }

    @Test
    fun envKeysAndValuesTurnLearningOff() {
        show(FakeItemEditor(source = FakeItemEditorSource(item = envDetail())))

        val fields = secretEditTexts()
        assertEquals(listOf("Variable", "Secret value", "Value", "Value", "Notes"), fields.map { it.hint.toString() })
        fields.forEach(::assertNoLearningAndNoSuggestions)
        assertFalse(semanticsText().contains(ENV_SECRET))
    }

    @Test
    fun theSshKeypairCardOffersThePostQuantumAlgorithmAndFillsBothKeys() {
        val fakes = FakeItemEditor(source = FakeItemEditorSource(item = null))
        val viewModel = show(fakes, itemId = null)
        compose.runOnIdle { viewModel.selectKind(SSH_KEY_KIND) }
        compose.waitForIdle()

        compose.onNodeWithText(ItemEditorTexts.SSH_MLDSA).assertExists()
        compose.onNodeWithText(ItemEditorTexts.GENERATE_SSH).performScrollTo().performClick()
        compose.waitForIdle()

        val byHint = secretEditTexts().associateBy { it.hint.toString() }
        assertEquals(PRIVATE_KEY, byHint.getValue("Private key *").text.toString())
        assertEquals(MLDSA_PUBLIC_KEY, byHint.getValue("Public key").text.toString())
        byHint.values.forEach(::assertNoLearningAndNoSuggestions)
        compose.onNodeWithText("SHA256:fingerprint").assertExists()
        assertFalse(semanticsText().contains("BEGIN OPENSSH"))
    }

    @Test
    fun leavingWithoutChangesAsksNothing() {
        show(FakeItemEditor(source = FakeItemEditorSource(item = null)), itemId = null)

        // The password made for a new login is nothing to lose.
        compose.runOnUiThread { guards.leave { closes++ } }
        compose.waitForIdle()

        assertEquals(1, closes)
        compose.onNodeWithText(ItemEditorTexts.DISCARD_TITLE).assertDoesNotExist()
    }

    @Test
    fun leavingWithChangesAsksFirstAndKeepEditingStays() {
        show()
        compose.onNodeWithText(ItemEditorTexts.NAME).performTextInput(" 2")

        compose.runOnUiThread { guards.leave { closes++ } }
        compose.waitForIdle()
        compose.onNodeWithText(ItemEditorTexts.DISCARD_TITLE).assertExists()
        assertEquals(0, closes)
        compose.onNodeWithText(ItemEditorTexts.KEEP_EDITING).performClick()
        compose.onNodeWithText(ItemEditorTexts.DISCARD_TITLE).assertDoesNotExist()
        assertEquals(0, closes)

        compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() }
        compose.waitForIdle()
        compose.onNodeWithText(ItemEditorTexts.DISCARD_TITLE).assertExists()
        compose.onNodeWithText(ItemEditorTexts.DISCARD).performClick()

        assertEquals(1, closes)
    }

    @Test
    fun typingASecretCountsAsAChangeAndTheShellsWaysOutAreHeldToo() {
        val viewModel = show()
        val passwordState = viewModel.secret(SecretSlot.Field("password"))
        val password = secretEditTexts().first { it.hint.toString() == "Password" }
        compose.runOnUiThread { password.onCreateInputConnection(EditorInfo())!!.commitText("!", 1) }
        compose.waitForIdle()
        assertTrue(viewModel.hasUnsavedChanges)

        var left = 0
        compose.runOnUiThread { guards.leave { left++ } }
        compose.waitForIdle()
        assertEquals("a tab or the app bar's Back is held", 0, left)
        compose.onNodeWithText(ItemEditorTexts.DISCARD).performClick()
        compose.waitForIdle()

        assertEquals(1, left)
        assertTrue("discarding wipes what was typed", passwordState.read().isEmpty)
        assertEquals(0, password.text.length)
    }

    @Test
    fun theUrlDialogAddsAnAppBindingWithItsMatchMode() {
        val viewModel = show()
        compose.onNodeWithText(ItemEditorTexts.ADD_URL).performScrollTo().performClick()
        compose.onNodeWithText(ItemEditorTexts.URL_FIELD).performTextInput("androidapp://com.example")
        compose.onNodeWithText("Exact address").performClick()
        compose.onNodeWithText(ItemEditorTexts.ADD).performClick()
        compose.waitForIdle()

        assertEquals("androidapp://com.example", viewModel.state.value.urls.last().url)
        assertEquals("exact", viewModel.state.value.urls.last().mode)
    }

    @Test
    fun saveIsOfferedOnlyWithAName() {
        val fakes = FakeItemEditor(source = FakeItemEditorSource(item = null))
        show(fakes, itemId = null)

        compose.onNodeWithText(ItemEditorTexts.SAVE).performClick()
        assertTrue(fakes.source.saves.isEmpty())
        compose.onNodeWithText(ItemEditorTexts.NAME).performTextInput("Mail")
        compose.onNodeWithText(ItemEditorTexts.SAVE).performClick()
        compose.waitForIdle()

        assertEquals("Mail", fakes.source.saves.single().third.name)
    }

    @Test
    fun aNewLoginStartsWithItsSiteAndAPasswordMadeForIt() {
        val viewModel = show(FakeItemEditor(source = FakeItemEditorSource(item = null)), itemId = null)

        compose.onNodeWithText("Website").performTextInput("juniper.example")
        compose.waitForIdle()

        assertEquals("Juniper", viewModel.state.value.name)
        val password = secretEditTexts().single()
        assertEquals(ItemEditorTexts.PASSWORD_MADE, password.hint.toString())
        assertEquals(OFFERED_PASSWORD, password.text.toString())
        assertFalse(semanticsText().contains(OFFERED_PASSWORD))
        compose.onNodeWithText("Very strong").assertExists()

        compose.runOnUiThread { password.onCreateInputConnection(EditorInfo())!!.commitText("!", 1) }
        compose.waitForIdle()
        assertEquals("Password", password.hint.toString())
        compose.onNodeWithText("Very strong").assertDoesNotExist()
    }

    @Test
    fun optionalPartsAreShownOnceTheyAreAdded() {
        show(FakeItemEditor(source = FakeItemEditorSource(item = null)), itemId = null)
        assertEquals(1, secretEditTexts().size)

        for (part in listOf(ItemEditorTexts.ADD_TOTP, ItemEditorTexts.NOTES, ItemEditorTexts.ADD_FIELD)) {
            compose.onNodeWithText(part).performScrollTo().performClick()
            compose.waitForIdle()
        }

        assertEquals(
            listOf(ItemEditorTexts.PASSWORD_MADE, "One-time code", "Value", "Notes"),
            secretEditTexts().map { it.hint.toString() },
        )
        secretEditTexts().forEach(::assertNoLearningAndNoSuggestions)
        // The field is called what its tile was: only the tile can be tapped.
        compose.onNode(hasText(ItemEditorTexts.ADD_TOTP) and hasClickAction()).assertDoesNotExist()
    }

    @Test
    fun theVaultChipPutsANewItemInAnotherVault() {
        val fakes = FakeItemEditor(source = FakeItemEditorSource(item = null))
        show(fakes, itemId = null)
        compose.onNodeWithText(ItemEditorTexts.NAME).performTextInput("Mail")

        compose.onNodeWithText("personal").performClick()
        compose.onNodeWithText("work").performClick()
        compose.waitForIdle()
        compose.onNodeWithText(ItemEditorTexts.SAVE).performClick()
        compose.waitForIdle()

        assertEquals(vault("work").reference, fakes.source.saves.single().first)
    }
}
