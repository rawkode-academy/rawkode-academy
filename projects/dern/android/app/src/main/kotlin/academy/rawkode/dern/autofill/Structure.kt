package academy.rawkode.dern.autofill

import android.app.assist.AssistStructure
import android.text.InputType
import android.view.View
import android.view.autofill.AutofillId

/** The login fields of a screen, and what was typed in them. */
data class LoginForm(
    val usernameIds: List<AutofillId>,
    val passwordIds: List<AutofillId>,
    val webDomain: String?,
    val packageName: String?,
    val username: String?,
    val password: String?,
) {
    val isEmpty get() = passwordIds.isEmpty() && usernameIds.isEmpty()
    val allIds get() = usernameIds + passwordIds
}

private val USERNAME_WORDS = Regex("(?i)user|e-?mail|login|account|identifier")
private val PASSWORD_HINTS = setOf(View.AUTOFILL_HINT_PASSWORD, "current-password", "new-password", "password")
private val USERNAME_HINTS = setOf(View.AUTOFILL_HINT_USERNAME, View.AUTOFILL_HINT_EMAIL_ADDRESS, "username", "email")

private enum class Kind { USERNAME, PASSWORD, OTHER_TEXT, NONE }

/** Finds the username and password fields of [structure]. */
fun parseLoginForm(structure: AssistStructure): LoginForm {
    val ordered = mutableListOf<Pair<AssistStructure.ViewNode, Kind>>()
    var webDomain: String? = null
    fun visit(node: AssistStructure.ViewNode) {
        if (webDomain == null) node.webDomain?.takeIf { it.isNotBlank() }?.let { webDomain = it }
        if (node.autofillId != null && node.autofillType == View.AUTOFILL_TYPE_TEXT) {
            ordered += node to kindOf(node)
        }
        for (i in 0 until node.childCount) visit(node.getChildAt(i))
    }
    for (i in 0 until structure.windowNodeCount) visit(structure.getWindowNodeAt(i).rootViewNode)

    val passwords = ordered.filter { it.second == Kind.PASSWORD }.map { it.first }
    val usernames = ordered.filter { it.second == Kind.USERNAME }.map { it.first }.toMutableList()
    // No field says it is the username: take the text field just before the
    // first password field.
    if (usernames.isEmpty() && passwords.isNotEmpty()) {
        val first = ordered.indexOfFirst { it.second == Kind.PASSWORD }
        ordered.subList(0, first).lastOrNull { it.second == Kind.OTHER_TEXT }?.let { usernames += it.first }
    }
    return LoginForm(
        usernameIds = usernames.mapNotNull { it.autofillId },
        passwordIds = passwords.mapNotNull { it.autofillId },
        webDomain = webDomain,
        packageName = structure.activityComponent?.packageName,
        username = usernames.firstNotNullOfOrNull { it.textValue() },
        password = passwords.firstNotNullOfOrNull { it.textValue() },
    )
}

private fun AssistStructure.ViewNode.textValue(): String? =
    autofillValue?.takeIf { it.isText }?.textValue?.toString()?.takeIf { it.isNotEmpty() }

private fun kindOf(node: AssistStructure.ViewNode): Kind {
    val hints = node.autofillHints.orEmpty().map { it.lowercase() }
    if (hints.any { it in PASSWORD_HINTS }) return Kind.PASSWORD
    if (hints.any { it in USERNAME_HINTS }) return Kind.USERNAME

    val html = node.htmlInfo
    if (html != null) {
        if (!html.tag.equals("input", ignoreCase = true)) return Kind.NONE
        val attrs = html.attributes.orEmpty().associate { it.first.lowercase() to (it.second ?: "") }
        val type = attrs["type"]?.lowercase() ?: "text"
        return when {
            type == "password" -> Kind.PASSWORD
            type == "email" -> Kind.USERNAME
            type != "text" && type != "tel" -> Kind.NONE
            listOf("name", "id", "autocomplete").any { USERNAME_WORDS.containsMatchIn(attrs[it] ?: "") } -> Kind.USERNAME
            else -> Kind.OTHER_TEXT
        }
    }

    val input = node.inputType
    if (input and InputType.TYPE_MASK_CLASS == InputType.TYPE_CLASS_TEXT) {
        when (input and InputType.TYPE_MASK_VARIATION) {
            InputType.TYPE_TEXT_VARIATION_PASSWORD,
            InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD,
            InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD -> return Kind.PASSWORD
            InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS,
            InputType.TYPE_TEXT_VARIATION_WEB_EMAIL_ADDRESS -> return Kind.USERNAME
        }
    }
    val words = listOfNotNull(node.idEntry, node.hint?.toString())
    if (words.any { USERNAME_WORDS.containsMatchIn(it) }) return Kind.USERNAME
    return if (node.className?.contains("EditText") == true) Kind.OTHER_TEXT else Kind.NONE
}
