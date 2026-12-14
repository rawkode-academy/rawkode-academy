package academy.rawkode.dern.lint

import com.android.tools.lint.detector.api.Category
import com.android.tools.lint.detector.api.Implementation
import com.android.tools.lint.detector.api.Issue
import com.android.tools.lint.detector.api.Scope
import com.android.tools.lint.detector.api.Severity
import java.util.EnumSet

/** Dern's static security guards (Android design §12.3). Every one is an error. */
internal object DernIssues {
    private val sourceOnly = Implementation(DernApiGuardDetector::class.java, Scope.JAVA_FILE_SCOPE)

    private fun issue(id: String, summary: String, explanation: String, implementation: Implementation = sourceOnly) =
        Issue.create(
            id = id,
            briefDescription = summary,
            explanation = explanation,
            category = Category.SECURITY,
            priority = 10,
            severity = Severity.ERROR,
            implementation = implementation,
        )

    val SelectableText = issue(
        id = "DernSelectableText",
        summary = "Selectable text in a feature module",
        explanation = """
            The system Copy menu of selectable text copies without `EXTRA_IS_SENSITIVE` and \
            without the timed clipboard wipe. Show secrets with `SecretValueText` and copy \
            through `SensitiveClipboard`.
        """,
        implementation = Implementation(
            DernApiGuardDetector::class.java,
            EnumSet.of(Scope.JAVA_FILE, Scope.RESOURCE_FILE),
            Scope.JAVA_FILE_SCOPE,
            Scope.RESOURCE_FILE_SCOPE,
        ),
    )

    val RawWindow = issue(
        id = "DernRawWindow",
        summary = "Unprotected dialog, sheet, popup or menu",
        explanation = """
            Dialogs, bottom sheets, popups and menus open windows of their own, which carry \
            neither the activity's `FLAG_SECURE` nor its privacy shield. Use `DernDialog`, \
            `DernAlertDialog`, `ConfirmDialog`, `DernBottomSheet`, `DernDropdownMenu` or \
            `DernExposedDropdownMenu` from `:core:ui`.
        """,
    )

    val RawTextField = issue(
        id = "DernRawTextField",
        summary = "Raw text field in a feature module",
        explanation = """
            Raw text fields let the keyboard learn and suggest what is typed, and do not \
            report keystrokes to the session clock. Use `SecretTextField`, \
            `TechnicalTextField` or `DernTextField` from `:core:ui`.
        """,
    )

    val ClipboardAccess = issue(
        id = "DernClipboardAccess",
        summary = "Clipboard access outside :app",
        explanation = """
            Every copy goes through `SensitiveClipboard`, which marks secrets sensitive and \
            has Rust wipe them after the expiry. Only `:app`'s adapter touches the clipboard.
        """,
    )

    val SavedSecret = issue(
        id = "DernSavedSecret",
        summary = "Secret state saved to instance state",
        explanation = """
            Saved instance state is a `Bundle` that can reach `system_server` and be written \
            to disk. Never use `rememberSaveable` in a file that handles `SecretInput`, \
            `SecretFieldState` or a secret-carrying generated record, and never use \
            `SavedStateHandle` in a feature module.
        """,
    )

    val LogArgument = issue(
        id = "DernLogArgument",
        summary = "Log call with a non-constant argument in :core:data",
        explanation = """
            The repository handles secrets and Rust error messages, which can quote input. \
            Log only constant text.
        """,
    )

    val BindingsInFeature = issue(
        id = "DernBindingsInFeature",
        summary = "Rust bindings used directly from a feature module",
        explanation = """
            Feature modules reach the Rust core only through `DernRepository`, which applies \
            the lock-epoch guard, the post-operation hooks and the error mapping. Do not use \
            `DernClient` or the bindings' free functions.
        """,
    )

    val NetworkAccess = issue(
        id = "DernNetworkAccess",
        summary = "Network request from Kotlin",
        explanation = """
            Kotlin makes no network requests of its own: every request goes through the Rust \
            core. Only `SignInLauncher` opens a URL, in a browser.
        """,
    )

    val all: List<Issue> = listOf(
        SelectableText,
        RawWindow,
        RawTextField,
        ClipboardAccess,
        SavedSecret,
        LogArgument,
        BindingsInFeature,
        NetworkAccess,
    )
}
