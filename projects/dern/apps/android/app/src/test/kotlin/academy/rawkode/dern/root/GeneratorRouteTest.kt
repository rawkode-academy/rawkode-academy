package academy.rawkode.dern.root

import academy.rawkode.dern.core.GeneratedSecretInfo
import academy.rawkode.dern.core.GeneratorHistoryInfo
import academy.rawkode.dern.core.GeneratorStrengthInfo
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.feature.generator.GeneratorDefaultsStore
import academy.rawkode.dern.feature.generator.GeneratorDependencies
import academy.rawkode.dern.feature.generator.GeneratorRequest
import academy.rawkode.dern.feature.generator.GeneratorSource
import academy.rawkode.dern.feature.generator.GeneratorTexts
import academy.rawkode.dern.feature.vaults.PasswordForLogin
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.ui.secure.SessionActivity
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config

/** The generator tab inside the unlocked session. */
@RunWith(AndroidJUnit4::class)
@Config(application = TestRootApplication::class)
class GeneratorRouteTest {
    @get:Rule
    val compose = createComposeRule()

    private class OneValueSource : GeneratorSource {
        val records = mutableListOf<Boolean>()

        override suspend fun generate(request: GeneratorRequest, record: Boolean): GeneratedSecretInfo {
            records += record
            return GeneratedSecretInfo(
                kind = "password",
                value = "generated-by-rust",
                publicValue = null,
                fingerprint = null,
                strength = GeneratorStrengthInfo(100.0, 90.0, 95.0, "strong", 94u),
            )
        }

        override suspend fun history(limit: UInt): List<GeneratorHistoryInfo> = emptyList()

        override suspend fun clearHistory() = Unit

        override suspend fun measure(secret: SecretInput): GeneratorStrengthInfo = error("not typed")
    }

    private object NoDefaults : GeneratorDefaultsStore {
        override fun load(): String? = null

        override fun save(json: String?) = Unit
    }

    private object NoClipboard : SensitiveClipboard {
        override val expiry: StateFlow<Long?> = MutableStateFlow(null)

        override suspend fun copyField(vault: String, item: String, field: String) = Unit

        override suspend fun copySecret(kind: SecretCopyKind, value: String) = Unit

        override suspend fun copyPublic(value: String) = Unit

        override suspend fun clearNow() = Unit

        override suspend fun refresh() = Unit
    }

    private fun show(session: SessionHolder, dependencies: RootDependencies) {
        compose.setContent {
            DernRoot(
                state = RootUiState(Root.Unlocked(session), 0),
                lockEpoch = 0,
                windowShielded = false,
                captureAllowed = false,
                sessionActivity = SessionActivity.None,
                onLock = {},
                routeContent = { route, holder -> FeatureRouteScreen(route, holder, dependencies) },
            )
        }
        compose.waitForIdle()
    }

    @Test
    fun theGeneratorTabShowsRustsValueUntilTheSessionEnds() {
        val source = OneValueSource()
        val dependencies = FakeRootDependencies().apply {
            generator = GeneratorDependencies(source, NoDefaults, NoClipboard, MutableStateFlow(0L))
        }
        val session = SessionHolder(0, "did:plc:first")
        session.selectTab(DernRoute.Generator)

        show(session, dependencies)

        compose.onNodeWithText("generated-by-rust").assertExists()
        compose.onNodeWithContentDescription(GeneratorTexts.MAKE_ANOTHER).assertExists()
        assertEquals("opening the tab records nothing", listOf(false), source.records)

        compose.runOnIdle { session.end() }
        compose.onNodeWithText("generated-by-rust").assertDoesNotExist()
        compose.onNodeWithTag(RootTags.UNLOCKED).assertDoesNotExist()
    }

    @Test
    fun aPasswordUsedInANewLoginIsHandedOverOnceAndWipedWhenTheSessionEnds() {
        val dependencies = FakeRootDependencies().apply {
            generator = GeneratorDependencies(OneValueSource(), NoDefaults, NoClipboard, MutableStateFlow(0L))
        }
        val session = SessionHolder(0, "did:plc:first")
        session.selectTab(DernRoute.Generator)
        show(session, dependencies)

        compose.onNodeWithText(GeneratorTexts.USE_IN_LOGIN).performClick()
        compose.waitForIdle()

        assertEquals(DernRoute.NewItem(null), session.backStack.last())
        assertFalse("the route holds no secret", session.backStack.last().toString().contains("generated-by-rust"))
        val handed = session.takePassword()!!
        assertEquals("generated-by-rust", handed.value.use { String(it) })
        assertNull("handed over once", session.takePassword())

        val waiting = PasswordForLogin(SecretInput.adopt("waiting".toCharArray()), "strong")
        compose.runOnIdle {
            session.openLoginWith(waiting)
            session.end()
        }
        assertTrue(waiting.value.isWiped)
    }

    @Test
    fun withoutGeneratorDependenciesTheTabShowsItsPlaceholder() {
        val session = SessionHolder(0, "did:plc:first")
        session.selectTab(DernRoute.Generator)

        show(session, FakeRootDependencies())

        compose.onNodeWithText("Generate passwords and passphrases here.").assertExists()
    }
}
