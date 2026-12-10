package academy.rawkode.dern.autofill

import android.app.assist.AssistStructure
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
    val packageName: String?,
    val username: String?,
    val password: String?,
) {
    val isEmpty get() = passwordIds.isEmpty() && usernameIds.isEmpty() && otpIds.isEmpty()
    val allIds get() = usernameIds + passwordIds + otpIds
}

private val USERNAME_WORDS = Regex("(?i)user|e-?mail|login|account|identifier")
private val OTP_WORDS = Regex("(?i)one.?time|otp|totp|2fa|mfa|two.?factor|verification.?code|auth.?code")
private val NEW_PASSWORD_WORDS =
    Regex("(?i)new.?pass|confirm|re-?type|repeat|sign.?up|register|(create|choose|set|make).{0,12}pass")
/** A field that asks for a person's name: seen next to a password, it is a sign-up form. */
private val PERSON_NAME_WORDS = Regex("(?i)^\\s*(full|first|last|display|your)?\\s*name\\s*$|full.?name|first.?name|last.?name|display.?name")
private val PASSWORD_HINTS = setOf(View.AUTOFILL_HINT_PASSWORD, "current-password", "password")
private val NEW_PASSWORD_HINTS = setOf("new-password", "newpassword")
private val USERNAME_HINTS = setOf(View.AUTOFILL_HINT_USERNAME, View.AUTOFILL_HINT_EMAIL_ADDRESS, "username", "email")
private val OTP_HINTS = setOf("one-time-code", "smsotpcode", "otp", "2facode")

private enum class Kind { USERNAME, PASSWORD, NEW_PASSWORD, OTP, OTHER_TEXT, NONE }

/** Finds the username, password and one-time code fields of [structure]. */
fun parseLoginForm(structure: AssistStructure): LoginForm {
    val ordered = mutableListOf<Pair<AssistStructure.ViewNode, Kind>>()
    var webDomain: String? = null
    fun visit(node: AssistStructure.ViewNode) {
        if (webDomain == null) node.webDomain?.takeIf { it.isNotBlank() }?.let { webDomain = it }
        if (node.autofillId != null && node.autofillType == View.AUTOFILL_TYPE_TEXT &&
            node.importantForAutofill != View.IMPORTANT_FOR_AUTOFILL_NO &&
            node.importantForAutofill != View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS
        ) {
            ordered += node to kindOf(node)
        }
        for (i in 0 until node.childCount) visit(node.getChildAt(i))
    }
    for (i in 0 until structure.windowNodeCount) visit(structure.getWindowNodeAt(i).rootViewNode)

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
        ordered.zipWithNext().any { (a, b) -> a.second == Kind.PASSWORD && b.second == Kind.PASSWORD } ||
        (passwords.isNotEmpty() && looksLikeSignUp(ordered))
    return LoginForm(
        usernameIds = usernames.mapNotNull { it.autofillId },
        passwordIds = passwords.mapNotNull { it.autofillId },
        otpIds = otps.mapNotNull { it.autofillId },
        newPassword = newPassword,
        webDomain = webDomain,
        packageName = structure.activityComponent?.packageName,
        username = usernames.firstNotNullOfOrNull { it.textValue() },
        password = passwords.firstNotNullOfOrNull { it.textValue() },
    )
}

/**
 * A lone password field next to a field for the person's name, or next to
 * three or more other text fields, is an account being made: a log-in form
 * never asks for those. Sign-up pages often have only one password field
 * and no `autocomplete` to say so.
 */
private fun looksLikeSignUp(fields: List<Pair<AssistStructure.ViewNode, Kind>>): Boolean {
    val text = fields.filter { it.second == Kind.USERNAME || it.second == Kind.OTHER_TEXT }
    if (text.any { (node, kind) -> kind == Kind.OTHER_TEXT && labelsOf(node).any { PERSON_NAME_WORDS.containsMatchIn(it) } }) {
        return true
    }
    return text.size >= 3
}

/** Everything a field says about itself: hints, labels and HTML attributes. */
private fun labelsOf(node: AssistStructure.ViewNode): List<String> {
    val html = node.htmlInfo?.attributes.orEmpty().associate { it.first.lowercase() to (it.second ?: "") }
    return listOfNotNull(
        node.idEntry,
        node.hint?.toString(),
        node.contentDescription?.toString(),
        html["name"],
        html["id"],
        html["placeholder"],
        html["aria-label"],
        html["autocomplete"],
    ).filter { it.isNotBlank() }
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
        val words = labelsOf(node)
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

    val words = labelsOf(node)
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
