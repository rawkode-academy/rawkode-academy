package academy.rawkode.dern.lint

import com.android.tools.lint.checks.infrastructure.LintDetectorTest.kotlin
import com.android.tools.lint.checks.infrastructure.TestFile

/** Just enough of Compose, AndroidX and the generated bindings for the guards to resolve. */
internal object Stubs {
    val all: Array<TestFile> = arrayOf(
        kotlin(
            """
            package androidx.compose.foundation.text.selection

            fun SelectionContainer(content: () -> Unit) {}
            """,
        ).indented(),
        kotlin(
            """
            package androidx.compose.foundation.text

            fun BasicTextField(value: String, onValueChange: (String) -> Unit) {}
            """,
        ).indented(),
        kotlin(
            """
            package androidx.compose.material3

            fun AlertDialog(onDismissRequest: () -> Unit) {}
            fun ModalBottomSheet(onDismissRequest: () -> Unit, content: () -> Unit) {}
            fun DropdownMenu(expanded: Boolean, onDismissRequest: () -> Unit, content: () -> Unit) {}
            fun TextField(value: String, onValueChange: (String) -> Unit) {}
            fun OutlinedTextField(value: String, onValueChange: (String) -> Unit) {}
            fun SecureTextField() {}
            fun ExposedDropdownMenuBox(
                expanded: Boolean,
                onExpandedChange: (Boolean) -> Unit,
                content: ExposedDropdownMenuBoxScope.() -> Unit,
            ) {}

            abstract class ExposedDropdownMenuBoxScope {
                fun ExposedDropdownMenu(expanded: Boolean, onDismissRequest: () -> Unit, content: () -> Unit) {}
            }
            """,
        ).indented(),
        kotlin(
            """
            package androidx.compose.ui.window

            fun Dialog(onDismissRequest: () -> Unit, content: () -> Unit) {}
            fun Popup(content: () -> Unit) {}
            """,
        ).indented(),
        kotlin(
            """
            package androidx.compose.ui.platform

            class CompositionLocal<T>(val current: T)
            interface ClipboardManager
            val LocalClipboardManager: CompositionLocal<ClipboardManager?> = CompositionLocal(null)
            """,
        ).indented(),
        kotlin(
            """
            package androidx.compose.runtime.saveable

            fun <T : Any> rememberSaveable(init: () -> T): T = init()
            """,
        ).indented(),
        kotlin(
            """
            package androidx.lifecycle

            class SavedStateHandle
            """,
        ).indented(),
        kotlin(
            """
            package academy.rawkode.dern.security

            class SecretInput
            """,
        ).indented(),
        kotlin(
            """
            package academy.rawkode.dern.core

            class DernClient {
                fun status(): Int = 0
            }

            class ItemDetail

            class ShamirSecretInfo

            fun generatePassword(length: UInt): String = ""
            """,
        ).indented(),
    )
}
