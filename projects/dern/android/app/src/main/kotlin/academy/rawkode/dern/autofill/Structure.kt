package academy.rawkode.dern.autofill

import android.app.assist.AssistStructure
import android.content.Context
import android.text.InputType
import android.view.View
import android.view.autofill.AutofillId

/** The login fields of a screen, and what was typed in them. */
data class LoginForm(
    val usernameIds: List<AutofillId>,
    val passwordIds: List<AutofillId>,
    /** Fields that ask for a one-time code. */
    val otpIds: List<AutofillId>,
    /** The form makes an account or changes a password: offer a new one. */
    val newPassword: Boolean,
    val webDomain: String?,
    val webScheme: String?,
    val packageName: String?,
    val trustedBrowser: Boolean,
    val conflictingWebDomain: Boolean,
    val username: String?,
    val password: String?,
) {
    val isEmpty get() = passwordIds.isEmpty() && usernameIds.isEmpty() && otpIds.isEmpty()
    val allIds get() = usernameIds + passwordIds + otpIds
}

private val USERNAME_WORDS = Regex("(?i)user|e-?mail|login|account|identifier")
private val OTP_WORDS = Regex("(?i)one.?time|otp|totp|2fa|mfa|two.?factor|verification.?code|auth.?code")
private val NEW_PASSWORD_WORDS = Regex("(?i)new.?pass|confirm|sign.?up|register|create")
private val PASSWORD_HINTS = setOf(View.AUTOFILL_HINT_PASSWORD, "current-password", "password")
private val NEW_PASSWORD_HINTS = setOf("new-password", "newpassword")
private val USERNAME_HINTS = setOf(View.AUTOFILL_HINT_USERNAME, View.AUTOFILL_HINT_EMAIL_ADDRESS, "username", "email")
private val OTP_HINTS = setOf("one-time-code", "smsotpcode", "otp", "2facode")
private val HIDDEN_CSS_PATTERN = Regex("(?i)(display\\s*:\\s*none|visibility\\s*:\\s*hidden)")

private enum class Kind { USERNAME, PASSWORD, NEW_PASSWORD, OTP, OTHER_TEXT, NONE }

/**
 * Finds the username, password and one-time code fields of [structure].
 *
 * When [allowHidden] is `false` (all fill requests), invisible, zero-alpha,
 * `View.GONE`, `View.INVISIBLE`, and zero-dimension views are excluded.
 * [webDomain] and [webScheme] are accepted ONLY from verified trusted browsers
 * and rejected if conflicting origins appear across windows or nodes.
 */
fun parseLoginForm(
    context: Context,
    structure: AssistStructure,
    allowHidden: Boolean = false,
): LoginForm {
    val packageName = structure.activityComponent?.packageName
    val trustedBrowser = TrustedBrowsers.isTrustedBrowser(context, packageName)

    val ordered = mutableListOf<Pair<AssistStructure.ViewNode, Kind>>()
    val seenDomains = LinkedHashSet<String>()
    val seenSchemes = LinkedHashSet<String>()

    fun isHtmlHidden(node: AssistStructure.ViewNode): Boolean {
        val html = node.htmlInfo ?: return false
        val attrs = html.attributes ?: return false
        for (pair in attrs) {
            val k = pair.first?.lowercase() ?: continue
            val v = pair.second?.lowercase() ?: ""
            if (k == "hidden") return true
            if (k == "aria-hidden" && v == "true") return true
            if (k == "style" && HIDDEN_CSS_PATTERN.containsMatchIn(v)) return true
        }
        return false
    }

    fun visit(node: AssistStructure.ViewNode, ancestorHidden: Boolean) {
        node.webDomain
            ?.trim()
            ?.trimEnd('.')
            ?.lowercase()
            ?.takeIf { it.isNotEmpty() }
            ?.let { seenDomains += it }
        node.webScheme
            ?.trim()
            ?.lowercase()
            ?.takeIf { it.isNotEmpty() }
            ?.let { seenSchemes += it }

        val selfHidden = !allowHidden && (
            ancestorHidden ||
                node.visibility != View.VISIBLE ||
                node.alpha <= 0.01f ||
                isHtmlHidden(node)
            )
        if (!selfHidden &&
            node.autofillId != null &&
            node.autofillType == View.AUTOFILL_TYPE_TEXT &&
            node.importantForAutofill != View.IMPORTANT_FOR_AUTOFILL_NO &&
            node.importantForAutofill != View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS
        ) {
            val hasBounds = allowHidden || (node.width > 0 && node.height > 0)
            if (hasBounds) {
                val kind = kindOf(node)
                if (kind != Kind.NONE) {
                    ordered += node to kind
                }
            }
        }
        for (i in 0 until node.childCount) {
            visit(node.getChildAt(i), selfHidden)
        }
    }

    for (i in 0 until structure.windowNodeCount) {
        visit(structure.getWindowNodeAt(i).rootViewNode, ancestorHidden = false)
    }

    val conflicting = trustedBrowser && (seenDomains.size > 1 || seenSchemes.size > 1)
    val webDomain = if (trustedBrowser && !conflicting) seenDomains.firstOrNull() else null
    val webScheme = if (trustedBrowser && !conflicting && webDomain != null) seenSchemes.firstOrNull() else null

    val passwords = ordered.filter { it.second == Kind.PASSWORD || it.second == Kind.NEW_PASSWORD }.map { it.first }
    val usernames = ordered.filter { it.second == Kind.USERNAME }.map { it.first }.toMutableList()
    val otps = ordered.filter { it.second == Kind.OTP }.map { it.first }
    // No field says it is the username: take the text field just before the
    // first password field.
    if (usernames.isEmpty() && passwords.isNotEmpty()) {
        val first = ordered.indexOfFirst { it.second == Kind.PASSWORD || it.second == Kind.NEW_PASSWORD }
        ordered.subList(0, first).lastOrNull { it.second == Kind.OTHER_TEXT }?.let { usernames += it.first }
    }
    // Two password fields one after the other are a password and its
    // confirmation, as on a sign-up page.
    val newPassword = ordered.any { it.second == Kind.NEW_PASSWORD } ||
        ordered.zipWithNext().any { (a, b) -> a.second == Kind.PASSWORD && b.second == Kind.PASSWORD }
    return LoginForm(
        usernameIds = usernames.mapNotNull { it.autofillId },
        passwordIds = passwords.mapNotNull { it.autofillId },
        otpIds = otps.mapNotNull { it.autofillId },
        newPassword = newPassword,
        webDomain = webDomain,
        webScheme = webScheme,
        packageName = packageName,
        trustedBrowser = trustedBrowser,
        conflictingWebDomain = conflicting,
        username = usernames.firstNotNullOfOrNull { it.textValue() },
        password = passwords.firstNotNullOfOrNull { it.textValue() },
    )
}

private fun AssistStructure.ViewNode.textValue(): String? =
    autofillValue?.takeIf { it.isText }?.textValue?.toString()?.takeIf { it.isNotEmpty() }

private fun kindOf(node: AssistStructure.ViewNode): Kind {
    val hints = node.autofillHints.orEmpty().map { it.lowercase() }
    if (hints.any { it in NEW_PASSWORD_HINTS }) return Kind.NEW_PASSWORD
    if (hints.any { it in PASSWORD_HINTS }) return Kind.PASSWORD
    if (hints.any { it in OTP_HINTS }) return Kind.OTP
    if (hints.any { it in USERNAME_HINTS }) return Kind.USERNAME

    val html = node.htmlInfo
    if (html != null) {
        if (!html.tag.equals("input", ignoreCase = true)) return Kind.NONE
        val attrs = html.attributes.orEmpty().associate { it.first.lowercase() to (it.second ?: "") }
        val type = attrs["type"]?.lowercase() ?: "text"
        val autocomplete = attrs["autocomplete"]?.lowercase().orEmpty()
        val words = listOf("name", "id", "autocomplete").map { attrs[it].orEmpty() }
        return when {
            type == "hidden" -> Kind.NONE
            "one-time-code" in autocomplete -> Kind.OTP
            type == "password" && "new-password" in autocomplete -> Kind.NEW_PASSWORD
            type == "password" && words.any { NEW_PASSWORD_WORDS.containsMatchIn(it) } -> Kind.NEW_PASSWORD
            type == "password" -> Kind.PASSWORD
            type == "email" -> Kind.USERNAME
            type != "text" && type != "tel" && type != "number" -> Kind.NONE
            words.any { OTP_WORDS.containsMatchIn(it) } -> Kind.OTP
            type == "number" -> Kind.NONE
            words.any { USERNAME_WORDS.containsMatchIn(it) } -> Kind.USERNAME
            else -> Kind.OTHER_TEXT
        }
    }

    val words = listOfNotNull(node.idEntry, node.hint?.toString())
    val input = node.inputType
    if (input and InputType.TYPE_MASK_CLASS == InputType.TYPE_CLASS_TEXT) {
        when (input and InputType.TYPE_MASK_VARIATION) {
            InputType.TYPE_TEXT_VARIATION_PASSWORD,
            InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD,
            InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD ->
                return if (words.any { NEW_PASSWORD_WORDS.containsMatchIn(it) }) Kind.NEW_PASSWORD else Kind.PASSWORD
            InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS,
            InputType.TYPE_TEXT_VARIATION_WEB_EMAIL_ADDRESS -> return Kind.USERNAME
        }
    }
    if (input and InputType.TYPE_MASK_CLASS == InputType.TYPE_CLASS_NUMBER) {
        if (input and InputType.TYPE_MASK_VARIATION == InputType.TYPE_NUMBER_VARIATION_PASSWORD) return Kind.PASSWORD
        return if (words.any { OTP_WORDS.containsMatchIn(it) }) Kind.OTP else Kind.NONE
    }
    if (words.any { OTP_WORDS.containsMatchIn(it) }) return Kind.OTP
    if (words.any { USERNAME_WORDS.containsMatchIn(it) }) return Kind.USERNAME
    return if (node.className?.contains("EditText") == true) Kind.OTHER_TEXT else Kind.NONE
}
