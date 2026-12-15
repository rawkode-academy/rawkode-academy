package academy.rawkode.dern.lint

import com.android.tools.lint.checks.infrastructure.LintDetectorTest
import com.android.tools.lint.checks.infrastructure.ProjectDescription
import com.android.tools.lint.checks.infrastructure.TestFile
import com.android.tools.lint.checks.infrastructure.TestMode
import com.android.tools.lint.detector.api.Detector
import com.android.tools.lint.detector.api.Issue

/**
 * Each guard of design §12.3 flags a sample violation in the module kind it
 * protects, and stays quiet where the code is allowed.
 */
class DernApiGuardDetectorTest : LintDetectorTest() {
    override fun getDetector(): Detector = DernApiGuardDetector()

    override fun getIssues(): List<Issue> = DernIssues.all

    private fun module(name: String, vararg files: TestFile): ProjectDescription =
        project(*files, *Stubs.all).name(name)

    private fun lintModule(name: String, vararg files: TestFile) =
        lint().allowMissingSdk().projects(module(name, *files)).run()

    // The import-alias test mode adds a second, aliased import of the class,
    // which the guard rightly flags too, so the outputs differ by one line.
    private fun lintModuleWithoutAliasMode(name: String, vararg files: TestFile) =
        lint().allowMissingSdk().skipTestModes(TestMode.IMPORT_ALIAS).projects(module(name, *files)).run()

    fun testSelectionContainerInAFeatureIsAnError() {
        lintModule(
            "feature-vaults",
            kotlin(
                """
                package academy.rawkode.dern.feature.vaults

                import androidx.compose.foundation.text.selection.SelectionContainer

                fun Detail() {
                    SelectionContainer { }
                }
                """,
            ).indented(),
        ).expectContains("[DernSelectableText]").expectErrorCount(1)
    }

    fun testSetTextIsSelectableTrueIsAnErrorAndFalseIsNot() {
        lintModule(
            "feature-vaults",
            kotlin(
                """
                package academy.rawkode.dern.feature.vaults

                import android.widget.TextView

                fun harden(view: TextView) {
                    view.setTextIsSelectable(true)
                    view.setTextIsSelectable(false)
                }
                """,
            ).indented(),
        ).expectContains("[DernSelectableText]").expectErrorCount(1)
    }

    fun testTextIsSelectableInAFeatureLayoutIsAnError() {
        lintModule(
            "feature-vaults",
            xml(
                "res/layout/detail.xml",
                """
                <TextView xmlns:android="http://schemas.android.com/apk/res/android"
                    android:layout_width="wrap_content"
                    android:layout_height="wrap_content"
                    android:textIsSelectable="true" />
                """,
            ).indented(),
        ).expectContains("[DernSelectableText]").expectErrorCount(1)
    }

    fun testRawComposeWindowsInAFeatureAreErrors() {
        lintModule(
            "feature-settings",
            kotlin(
                """
                package academy.rawkode.dern.feature.settings

                import androidx.compose.material3.AlertDialog
                import androidx.compose.material3.DropdownMenu
                import androidx.compose.material3.ModalBottomSheet
                import androidx.compose.ui.window.Dialog
                import androidx.compose.ui.window.Popup

                fun Screen() {
                    AlertDialog(onDismissRequest = {})
                    Dialog(onDismissRequest = {}) { }
                    ModalBottomSheet(onDismissRequest = {}) { }
                    DropdownMenu(expanded = true, onDismissRequest = {}) { }
                    Popup { }
                }
                """,
            ).indented(),
        ).expectContains("[DernRawWindow]").expectErrorCount(5)
    }

    fun testExposedDropdownMenusInAFeatureAreErrors() {
        lintModule(
            "feature-settings",
            kotlin(
                """
                package academy.rawkode.dern.feature.settings

                import androidx.compose.material3.ExposedDropdownMenuBox

                fun Picker() {
                    ExposedDropdownMenuBox(expanded = true, onExpandedChange = {}) {
                        ExposedDropdownMenu(expanded = true, onDismissRequest = {}) { }
                    }
                }
                """,
            ).indented(),
        ).expectContains("[DernRawWindow]").expectErrorCount(2)
    }

    fun testWindowsInCoreUiAreAllowed() {
        lintModule(
            "core-ui",
            kotlin(
                """
                package academy.rawkode.dern.ui.window

                import androidx.compose.ui.window.Dialog

                fun DernDialog() {
                    Dialog(onDismissRequest = {}) { }
                }
                """,
            ).indented(),
        ).expectClean()
    }

    fun testRawTextFieldsInAFeatureAreErrors() {
        lintModule(
            "feature-onboarding",
            kotlin(
                """
                package academy.rawkode.dern.feature.onboarding

                import androidx.compose.foundation.text.BasicTextField
                import androidx.compose.material3.OutlinedTextField
                import androidx.compose.material3.SecureTextField
                import androidx.compose.material3.TextField

                fun Form() {
                    TextField(value = "", onValueChange = {})
                    OutlinedTextField(value = "", onValueChange = {})
                    BasicTextField(value = "", onValueChange = {})
                    SecureTextField()
                }
                """,
            ).indented(),
        ).expectContains("[DernRawTextField]").expectErrorCount(4)
    }

    fun testClipboardOutsideAppIsAnError() {
        lintModule(
            "core-data",
            kotlin(
                """
                package academy.rawkode.dern.data

                import android.content.ClipboardManager
                import android.content.Context

                fun copy(context: Context) {
                    val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE)
                }
                """,
            ).indented(),
        ).expectContains("[DernClipboardAccess]").expectErrorCount(2)
    }

    fun testComposeClipboardInAFeatureIsAnError() {
        lintModule(
            "feature-vaults",
            kotlin(
                """
                package academy.rawkode.dern.feature.vaults

                import androidx.compose.ui.platform.LocalClipboardManager

                fun Copy() {
                    val clipboard = LocalClipboardManager.current
                }
                """,
            ).indented(),
        ).expectContains("[DernClipboardAccess]")
    }

    fun testClipboardInAppIsAllowed() {
        lintModule(
            "app",
            kotlin(
                """
                package academy.rawkode.dern

                import android.content.ClipboardManager
                import android.content.Context

                fun copy(context: Context) {
                    val clipboard = context.getSystemService(ClipboardManager::class.java)
                }
                """,
            ).indented(),
        ).expectClean()
    }

    fun testRememberSaveableNextToASecretIsAnError() {
        lintModule(
            "core-ui",
            kotlin(
                """
                package academy.rawkode.dern.ui.text

                import academy.rawkode.dern.security.SecretInput
                import androidx.compose.runtime.saveable.rememberSaveable

                fun Field() {
                    val draft = rememberSaveable { "" }
                }
                """,
            ).indented(),
        ).expectContains("[DernSavedSecret]").expectErrorCount(1)
    }

    fun testRememberSaveableNextToAGeneratedSecretRecordIsAnError() {
        lintModule(
            "feature-vaults",
            kotlin(
                """
                package academy.rawkode.dern.feature.vaults

                import academy.rawkode.dern.core.ItemDetail
                import androidx.compose.runtime.saveable.rememberSaveable

                fun Detail(item: ItemDetail) {
                    val expanded = rememberSaveable { false }
                }
                """,
            ).indented(),
        ).expectContains("[DernSavedSecret]").expectErrorCount(1)
    }

    fun testRememberSaveableNextToARecoveredShamirSecretIsAnError() {
        lintModule(
            "feature-recovery",
            kotlin(
                """
                package academy.rawkode.dern.recovery

                import academy.rawkode.dern.core.ShamirSecretInfo
                import androidx.compose.runtime.saveable.rememberSaveable

                fun Recovered(secret: ShamirSecretInfo) {
                    val revealed = rememberSaveable { false }
                }
                """,
            ).indented(),
        ).expectContains("[DernSavedSecret]").expectErrorCount(1)
    }

    fun testRememberSaveableWithoutSecretsIsAllowed() {
        lintModule(
            "feature-settings",
            kotlin(
                """
                package academy.rawkode.dern.feature.settings

                import androidx.compose.runtime.saveable.rememberSaveable

                fun Tabs() {
                    val tab = rememberSaveable { 0 }
                }
                """,
            ).indented(),
        ).expectClean()
    }

    fun testSavedStateHandleInAFeatureIsAnError() {
        lintModuleWithoutAliasMode(
            "feature-vaults",
            kotlin(
                """
                package academy.rawkode.dern.feature.vaults

                import androidx.lifecycle.SavedStateHandle

                class DetailViewModel(handle: SavedStateHandle)
                """,
            ).indented(),
        ).expectContains("[DernSavedSecret]").expectErrorCount(1)
    }

    fun testLogWithANonConstantArgumentInCoreDataIsAnError() {
        lintModule(
            "core-data",
            kotlin(
                """
                package academy.rawkode.dern.data

                import android.util.Log

                fun failed(error: Exception) {
                    Log.w("Dern", "unlock failed")
                    Log.w("Dern", "unlock failed: " + error.message)
                    Log.e("Dern", "unlock failed", error)
                }
                """,
            ).indented(),
        ).expectContains("[DernLogArgument]").expectErrorCount(2)
    }

    fun testDernClientInAFeatureIsAnError() {
        lintModuleWithoutAliasMode(
            "feature-vaults",
            kotlin(
                """
                package academy.rawkode.dern.feature.vaults

                import academy.rawkode.dern.core.DernClient

                fun load(client: DernClient) {
                    client.status()
                }
                """,
            ).indented(),
        ).expectContains("[DernBindingsInFeature]").expectErrorCount(2)
    }

    fun testBindingsFreeFunctionInAFeatureIsAnError() {
        lintModule(
            "feature-generator",
            kotlin(
                """
                package academy.rawkode.dern.feature.generator

                import academy.rawkode.dern.core.generatePassword

                fun generate() {
                    generatePassword(20u)
                }
                """,
            ).indented(),
        ).expectContains("[DernBindingsInFeature]").expectErrorCount(1)
    }

    fun testDernClientInCoreDataIsAllowed() {
        lintModule(
            "core-data",
            kotlin(
                """
                package academy.rawkode.dern.data

                import academy.rawkode.dern.core.DernClient

                fun load(client: DernClient) {
                    client.status()
                }
                """,
            ).indented(),
        ).expectClean()
    }

    fun testHttpUrlConnectionIsAnErrorEverywhere() {
        lintModule(
            "core-data",
            kotlin(
                """
                package academy.rawkode.dern.data

                import java.net.URL

                fun fetch(url: URL) {
                    url.openConnection()
                }
                """,
            ).indented(),
        ).expectContains("[DernNetworkAccess]").expectErrorCount(1)
    }

    fun testNetworkInSignInLauncherIsAllowed() {
        lintModule(
            "app",
            kotlin(
                "src/main/kotlin/academy/rawkode/dern/SignInLauncher.kt",
                """
                package academy.rawkode.dern

                import java.net.URL

                fun probe(url: URL) {
                    url.openConnection()
                }
                """,
            ).indented(),
        ).expectClean()
    }

    fun testNetworkInASignInLauncherOutsideTheAppIsReported() {
        for (module in listOf("feature-vaults", "core-data", "core-ui")) {
            lintModule(
                module,
                kotlin(
                    "src/main/kotlin/academy/rawkode/dern/SignInLauncher.kt",
                    """
                    package academy.rawkode.dern

                    import java.net.URL

                    fun probe(url: URL) {
                        url.openConnection()
                    }
                    """,
                ).indented(),
            ).expectContains("[DernNetworkAccess]").expectErrorCount(1)
        }
    }

    fun testModulePathsAreClassified() {
        assertEquals(DernModule.Feature, DernModule.fromPath(":feature:vaults"))
        assertEquals(DernModule.Feature, DernModule.fromPath("feature-vaults"))
        assertEquals(DernModule.CoreData, DernModule.fromPath(":core:data"))
        assertEquals(DernModule.Core, DernModule.fromPath(":core:ui"))
        assertEquals(DernModule.App, DernModule.fromPath(":app"))
        assertEquals(DernModule.App, DernModule.fromPath(":platform"))
        assertEquals(DernModule.Other, DernModule.fromPath(":bindings"))
    }
}
