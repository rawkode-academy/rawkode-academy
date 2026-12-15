package academy.rawkode.dern.lint

import com.android.SdkConstants
import com.android.resources.ResourceFolderType
import com.android.tools.lint.client.api.UElementHandler
import com.android.tools.lint.detector.api.ConstantEvaluator
import com.android.tools.lint.detector.api.Detector
import com.android.tools.lint.detector.api.Issue
import com.android.tools.lint.detector.api.JavaContext
import com.android.tools.lint.detector.api.Location
import com.android.tools.lint.detector.api.SourceCodeScanner
import com.android.tools.lint.detector.api.XmlContext
import com.android.tools.lint.detector.api.XmlScanner
import com.intellij.psi.PsiClass
import com.intellij.psi.PsiClassType
import com.intellij.psi.PsiElement
import com.intellij.psi.PsiMember
import com.intellij.psi.PsiMethod
import org.jetbrains.uast.UCallExpression
import org.jetbrains.uast.UClassLiteralExpression
import org.jetbrains.uast.UElement
import org.jetbrains.uast.UImportStatement
import org.jetbrains.uast.USimpleNameReferenceExpression
import org.jetbrains.uast.getContainingUFile
import org.w3c.dom.Attr

/**
 * Dern's static guards (Android design §12.3): one detector that resolves
 * every import, call, class literal and name reference to the symbols it
 * names and checks them against the rules for the module being linted.
 */
class DernApiGuardDetector : Detector(), SourceCodeScanner, XmlScanner {
    /** A forbidden set of symbols, where it is forbidden, and what to say. */
    private class Rule(
        val issue: Issue,
        val appliesTo: (DernModule) -> Boolean,
        val symbols: Set<String>,
        val message: String,
        val matches: (PsiElement) -> Boolean = { false },
    )

    private val reported = HashSet<String>()

    override fun getApplicableUastTypes(): List<Class<out UElement>> = listOf(
        UImportStatement::class.java,
        UCallExpression::class.java,
        UClassLiteralExpression::class.java,
        USimpleNameReferenceExpression::class.java,
    )

    override fun createUastHandler(context: JavaContext): UElementHandler {
        val module = DernModule.of(context)
        val rules = Rules.filter { it.appliesTo(module) }
        // Only the platform adapters' sign-in launcher may open the loopback
        // probe; a file of that name in any other module gets no exemption.
        val exemptFromNetwork = module.isApp && context.file.name == SIGN_IN_LAUNCHER_FILE
        return object : UElementHandler() {
            override fun visitImportStatement(node: UImportStatement) {
                val resolved = node.resolve() as? PsiClass ?: return
                check(node, resolved)
            }

            override fun visitCallExpression(node: UCallExpression) {
                val method = node.resolve() ?: return
                if (method.name == "setTextIsSelectable" && node.valueArguments.firstOrNull()
                        ?.let { ConstantEvaluator.evaluate(null, it) } == false
                ) {
                    return
                }
                check(node, method)
                checkSavedSecret(node, method)
                checkLogArgument(node, method)
            }

            override fun visitClassLiteralExpression(node: UClassLiteralExpression) {
                val resolved = (node.type as? PsiClassType)?.resolve() ?: return
                check(node, resolved)
            }

            override fun visitSimpleNameReferenceExpression(node: USimpleNameReferenceExpression) {
                // Calls and types are checked above; this catches fields and
                // properties such as Context.CLIPBOARD_SERVICE or
                // LocalClipboardManager.current.
                val resolved = node.resolve() as? PsiMember ?: return
                if (resolved is PsiClass) return
                if (resolved is PsiMethod && !resolved.name.startsWith("get")) return
                check(node, resolved)
            }

            private fun check(node: UElement, resolved: PsiElement) {
                val names = symbolNames(context, resolved)
                for (rule in rules) {
                    if (rule.issue == DernIssues.NetworkAccess && exemptFromNetwork) continue
                    if (names.any { it in rule.symbols } || rule.matches(resolved)) {
                        report(context, rule.issue, node, rule.message)
                    }
                }
            }

            private fun checkSavedSecret(node: UCallExpression, method: PsiMethod) {
                if (method.name != "rememberSaveable" || packageOf(context, method) != SAVEABLE_PACKAGE) return
                val imports = node.getContainingUFile()?.imports.orEmpty()
                val secretImport = imports.firstOrNull { import ->
                    val text = import.importReference?.asSourceString() ?: return@firstOrNull false
                    text in SecretTypes || (import.isOnDemand && text == BINDINGS_PACKAGE)
                }
                if (secretImport != null) {
                    report(
                        context,
                        DernIssues.SavedSecret,
                        node,
                        "`rememberSaveable` in a file that uses " +
                            "`${secretImport.importReference?.asSourceString()}`: secrets never go into saved state",
                    )
                }
            }

            private fun checkLogArgument(node: UCallExpression, method: PsiMethod) {
                if (module != DernModule.CoreData) return
                if (method.containingClass?.qualifiedName != "android.util.Log") return
                if (method.name !in LogMethods) return
                if (node.valueArguments.any { ConstantEvaluator.evaluate(null, it) == null }) {
                    report(
                        context,
                        DernIssues.LogArgument,
                        node,
                        "`Log.${method.name}` with a non-constant argument: log only constant text",
                    )
                }
            }
        }
    }

    override fun getApplicableAttributes(): Collection<String> = listOf("textIsSelectable")

    override fun appliesTo(folderType: ResourceFolderType): Boolean = folderType == ResourceFolderType.LAYOUT

    override fun visitAttribute(context: XmlContext, attribute: Attr) {
        if (attribute.namespaceURI != SdkConstants.ANDROID_URI) return
        if (DernModule.of(context) != DernModule.Feature) return
        if (attribute.value != "true") return
        context.report(
            DernIssues.SelectableText,
            attribute,
            context.getLocation(attribute),
            "`android:textIsSelectable` in a feature module: use `SecretValueText` and an explicit copy button",
        )
    }

    private fun report(context: JavaContext, issue: Issue, node: UElement, message: String) {
        val location: Location = context.getLocation(node)
        val line = location.start?.line ?: -1
        if (!reported.add("${context.file.path}:$line:${issue.id}")) return
        context.report(issue, node, location, message)
    }

    private companion object {
        const val SIGN_IN_LAUNCHER_FILE = "SignInLauncher.kt"
        const val SAVEABLE_PACKAGE = "androidx.compose.runtime.saveable"
        const val BINDINGS_PACKAGE = "academy.rawkode.dern.core"

        val LogMethods = setOf("v", "d", "i", "w", "e", "wtf", "println")

        /** Types whose presence in a file means it handles secrets. */
        val SecretTypes: Set<String> = buildSet {
            add("academy.rawkode.dern.security.SecretInput")
            add("academy.rawkode.dern.ui.text.SecretFieldState")
            // Generated UniFFI records that carry secret values.
            listOf(
                "ItemDetail", "ItemField", "ItemInput", "RichItemInput", "CustomFieldEntry",
                "CustomSectionEntry", "ItemHistoryVersion", "ItemVersionDiffEntry", "TotpCode",
                "TotpEntry", "LoginEntry", "CardEntry", "IdentityEntry", "GeneratedSecretInfo",
                "GeneratorHistoryInfo", "ClipboardSinkRecord", "Protection", "ShamirSecretInfo",
                "ShamirSplitInfo", "ShamirShareInfo", "QrMatrix",
            ).forEach { add("$BINDINGS_PACKAGE.$it") }
        }

        private fun feature(module: DernModule) = module == DernModule.Feature

        val Rules: List<Rule> = listOf(
            Rule(
                issue = DernIssues.SelectableText,
                appliesTo = ::feature,
                symbols = setOf(
                    "androidx.compose.foundation.text.selection.SelectionContainer",
                    "android.widget.TextView.setTextIsSelectable",
                ),
                message = "Selectable text in a feature module: use `SecretValueText` and an explicit copy button",
            ),
            Rule(
                issue = DernIssues.RawWindow,
                appliesTo = ::feature,
                symbols = buildSet {
                    for (name in listOf("AlertDialog", "BasicAlertDialog", "ModalBottomSheet", "DropdownMenu")) {
                        add("androidx.compose.material3.$name")
                        add("androidx.compose.material.$name")
                    }
                    add("androidx.compose.material3.ExposedDropdownMenuBox")
                    add("androidx.compose.material3.ExposedDropdownMenuBoxScope.ExposedDropdownMenu")
                    add("androidx.compose.material.ExposedDropdownMenuBox")
                    add("androidx.compose.ui.window.Dialog")
                    add("androidx.compose.ui.window.Popup")
                    add("android.app.Dialog")
                    add("android.app.AlertDialog")
                    add("android.app.AlertDialog.Builder")
                    add("android.widget.PopupWindow")
                    add("android.widget.PopupMenu")
                },
                message = "Unprotected window: use the `Dern*` dialog, sheet and menu wrappers from `:core:ui`",
            ),
            Rule(
                issue = DernIssues.RawTextField,
                appliesTo = ::feature,
                symbols = buildSet {
                    for (name in listOf("TextField", "OutlinedTextField", "SecureTextField", "OutlinedSecureTextField")) {
                        add("androidx.compose.material3.$name")
                        add("androidx.compose.material.$name")
                    }
                    add("androidx.compose.foundation.text.BasicTextField")
                    add("androidx.compose.foundation.text.BasicSecureTextField")
                    add("android.widget.EditText")
                },
                message = "Raw text field: use `SecretTextField`, `TechnicalTextField` or `DernTextField` from `:core:ui`",
            ),
            Rule(
                issue = DernIssues.ClipboardAccess,
                appliesTo = { !it.isApp },
                symbols = setOf(
                    "android.content.ClipboardManager",
                    "android.text.ClipboardManager",
                    "android.content.Context.CLIPBOARD_SERVICE",
                    "androidx.compose.ui.platform.ClipboardManager",
                    "androidx.compose.ui.platform.Clipboard",
                    "androidx.compose.ui.platform.LocalClipboardManager",
                    "androidx.compose.ui.platform.LocalClipboard",
                ),
                message = "Clipboard access outside `:app`: copy through `SensitiveClipboard`",
            ),
            Rule(
                issue = DernIssues.SavedSecret,
                appliesTo = ::feature,
                symbols = setOf("androidx.lifecycle.SavedStateHandle"),
                message = "`SavedStateHandle` in a feature module: screen state is never saved to instance state",
            ),
            Rule(
                issue = DernIssues.BindingsInFeature,
                appliesTo = ::feature,
                symbols = setOf("$BINDINGS_PACKAGE.DernClient"),
                message = "Rust bindings used from a feature module: go through `DernRepository`",
                matches = ::isBindingsFreeFunction,
            ),
            Rule(
                issue = DernIssues.NetworkAccess,
                appliesTo = { true },
                symbols = setOf(
                    "java.net.HttpURLConnection",
                    "javax.net.ssl.HttpsURLConnection",
                    "java.net.URL.openConnection",
                    "java.net.URL.openStream",
                    "java.net.URL.getContent",
                    "java.net.http.HttpClient",
                    "android.net.http.HttpEngine",
                    "okhttp3.OkHttpClient",
                    "io.ktor.client.HttpClient",
                    "org.apache.http.client.HttpClient",
                    "com.android.volley.RequestQueue",
                ),
                message = "Network request from Kotlin: every request goes through the Rust core",
            ),
        )

        /** A top-level function of the generated bindings (`academy.rawkode.dern.core.*Kt`). */
        fun isBindingsFreeFunction(element: PsiElement): Boolean {
            val method = element as? PsiMethod ?: return false
            if (method.isConstructor) return false
            val owner = method.containingClass ?: return false
            val ownerName = owner.qualifiedName ?: return false
            return ownerName.substringBeforeLast('.') == BINDINGS_PACKAGE && ownerName.endsWith("Kt")
        }

        fun packageOf(context: JavaContext, element: PsiElement): String? =
            context.evaluator.getPackage(element)?.qualifiedName

        /**
         * The names [element] can be matched by: a class's qualified name; for
         * a member, its class's qualified name plus the member name, and its
         * package plus the member name (Kotlin top-level functions and
         * properties live in `FileKt` classes), with getters also under the
         * property name. A member also counts as a use of its class.
         */
        fun symbolNames(context: JavaContext, element: PsiElement): Set<String> {
            if (element is PsiClass) {
                return buildSet {
                    element.qualifiedName?.let(::add)
                }
            }
            val member = element as? PsiMember ?: return emptySet()
            val owner = member.containingClass
            val ownerName = owner?.qualifiedName
            val packageName = packageOf(context, member)
            val memberNames = buildList {
                val name = member.name ?: return@buildList
                add(name)
                if (member is PsiMethod && name.startsWith("get") && name.length > 3) {
                    add(name.removePrefix("get"))
                }
            }
            return buildSet {
                if (ownerName != null) {
                    add(ownerName)
                    memberNames.forEach { add("$ownerName.$it") }
                }
                if (packageName != null) memberNames.forEach { add("$packageName.$it") }
            }
        }
    }
}
