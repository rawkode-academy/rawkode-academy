package academy.rawkode.dern.autofill

import android.app.assist.AssistStructure
import android.content.Context
import android.text.InputType
import android.view.View
import android.view.autofill.AutofillId

/** Payment card fields detected on the screen. */
data class CardFields(
    val holderIds: List<AutofillId> = emptyList(),
    val numberIds: List<AutofillId> = emptyList(),
    val expiryIds: List<AutofillId> = emptyList(),
    val expiryMonthIds: List<AutofillId> = emptyList(),
    val expiryYearIds: List<AutofillId> = emptyList(),
    val cvcIds: List<AutofillId> = emptyList(),
) {
    val isEmpty: Boolean
        get() = holderIds.isEmpty() && numberIds.isEmpty() && expiryIds.isEmpty() &&
            expiryMonthIds.isEmpty() && expiryYearIds.isEmpty() && cvcIds.isEmpty()

    val allIds: List<AutofillId>
        get() = holderIds + numberIds + expiryIds + expiryMonthIds + expiryYearIds + cvcIds
}

/** Identity, contact, address, and travel-document fields detected on the screen. */
data class IdentityFields(
    val fullNameIds: List<AutofillId> = emptyList(),
    val firstNameIds: List<AutofillId> = emptyList(),
    val lastNameIds: List<AutofillId> = emptyList(),
    val emailIds: List<AutofillId> = emptyList(),
    val phoneIds: List<AutofillId> = emptyList(),
    val streetIds: List<AutofillId> = emptyList(),
    val cityIds: List<AutofillId> = emptyList(),
    val regionIds: List<AutofillId> = emptyList(),
    val postalCodeIds: List<AutofillId> = emptyList(),
    val countryIds: List<AutofillId> = emptyList(),
    val birthDateIds: List<AutofillId> = emptyList(),
    val companyIds: List<AutofillId> = emptyList(),
    val docNumberIds: List<AutofillId> = emptyList(),
    val docExpiryIds: List<AutofillId> = emptyList(),
) {
    val isEmpty: Boolean
        get() = fullNameIds.isEmpty() && firstNameIds.isEmpty() && lastNameIds.isEmpty() &&
            emailIds.isEmpty() && phoneIds.isEmpty() && streetIds.isEmpty() &&
            cityIds.isEmpty() && regionIds.isEmpty() && postalCodeIds.isEmpty() &&
            countryIds.isEmpty() && birthDateIds.isEmpty() && companyIds.isEmpty() &&
            docNumberIds.isEmpty() && docExpiryIds.isEmpty()

    val allIds: List<AutofillId>
        get() = fullNameIds + firstNameIds + lastNameIds + emailIds + phoneIds +
            streetIds + cityIds + regionIds + postalCodeIds + countryIds +
            birthDateIds + companyIds + docNumberIds + docExpiryIds
}

/** The autofill fields of a screen, and what was typed in login fields. */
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
    val cards: CardFields = CardFields(),
    val identity: IdentityFields = IdentityFields(),
    /** Focused visible text target for explicit `FillRequest.FLAG_MANUAL_REQUEST` when no structured form is present. */
    val manualIds: List<AutofillId> = emptyList(),
) {
    val hasLogin get() = passwordIds.isNotEmpty() || usernameIds.isNotEmpty() || otpIds.isNotEmpty()
    val hasCard get() = !cards.isEmpty
    val hasIdentity get() = !identity.isEmpty
    val hasManual get() = manualIds.isNotEmpty()
    val isOtpOnly get() = otpIds.isNotEmpty() && passwordIds.isEmpty() && usernameIds.isEmpty()
    val isEmpty get() = !hasLogin && !hasCard && !hasIdentity && !hasManual
    val loginIds get() = usernameIds + passwordIds + otpIds
    val allIds get() = (loginIds + cards.allIds + identity.allIds + manualIds).distinct()
}

private val NON_TEXT_HTML_INPUT_TYPES = setOf(
    "hidden", "submit", "button", "reset", "checkbox", "radio", "file", "image", "range", "color",
)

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
private val HIDDEN_CSS_PATTERN = Regex("(?i)(display\\s*:\\s*none|visibility\\s*:\\s*hidden)")

private val CC_NUMBER_WORDS = Regex("(?i)card.?number|cc.?num|credit.?card.?num|debit.?card")
private val CC_HOLDER_WORDS = Regex("(?i)card.?holder|name.?on.?card|cc.?name")
private val CC_EXPIRY_WORDS = Regex("(?i)expir|exp.?date|mm\\s*/\\s*yy|cc.?exp")
private val CC_CVC_WORDS = Regex("(?i)\\b(cvc|cvv|csc|cid)\\b|security.?code|card.?code")

private val FIRST_NAME_WORDS = Regex("(?i)first.?name|given.?name|fname")
private val LAST_NAME_WORDS = Regex("(?i)last.?name|family.?name|surname|lname")
private val FULL_NAME_WORDS = Regex("(?i)\\bfull.?name\\b|\\byour.?name\\b")
private val PHONE_WORDS = Regex("(?i)\\bphone\\b|mobile|telephone|\\btel\\b")
private val STREET_WORDS = Regex("(?i)street|address.?line|addr1")
private val CITY_WORDS = Regex("(?i)\\bcity\\b|town|locality")
private val REGION_WORDS = Regex("(?i)\\bstate\\b|province|region")
private val POSTAL_WORDS = Regex("(?i)postal|zip.?code|\\bzip\\b|postcode")
private val COUNTRY_WORDS = Regex("(?i)\\bcountry\\b")
private val BDAY_WORDS = Regex("(?i)birth.?date|date.?of.?birth|\\bdob\\b|\\bbday\\b")
private val COMPANY_WORDS = Regex("(?i)company|organization|organisation|employer")
private val DOC_NUMBER_WORDS = Regex("(?i)passport.?num|licen[cs]e.?num|document.?num")

private enum class Kind {
    USERNAME, PASSWORD, NEW_PASSWORD, OTP,
    CC_HOLDER, CC_NUMBER, CC_EXPIRY, CC_EXP_MONTH, CC_EXP_YEAR, CC_CVC,
    ID_FULL_NAME, ID_FIRST_NAME, ID_LAST_NAME, ID_EMAIL, ID_PHONE,
    ID_STREET, ID_CITY, ID_REGION, ID_POSTAL, ID_COUNTRY, ID_BDAY,
    ID_COMPANY, ID_DOC_NUMBER, ID_DOC_EXPIRY,
    OTHER_TEXT, NONE,
}

/**
 * Finds the login, payment card, and identity fields of [structure].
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
    manualRequest: Boolean = false,
): LoginForm {
    val packageName = structure.activityComponent?.packageName
    val trustedBrowser = TrustedBrowsers.isTrustedBrowser(context, packageName)

    val ordered = mutableListOf<Pair<AssistStructure.ViewNode, Kind>>()
    val seenDomains = LinkedHashSet<String>()
    val seenSchemes = LinkedHashSet<String>()
    var focusedManualId: AutofillId? = null
    var firstManualId: AutofillId? = null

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
                if (isManualTextTarget(node, kind)) {
                    val id = node.autofillId
                    if (id != null) {
                        if (node.isFocused && focusedManualId == null) {
                            focusedManualId = id
                        }
                        if (firstManualId == null) {
                            firstManualId = id
                        }
                    }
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
    val usernames = ordered.filter { it.second == Kind.USERNAME || it.second == Kind.ID_EMAIL }.map { it.first }.toMutableList()
    val otps = ordered.filter { it.second == Kind.OTP }.map { it.first }
    // No field says it is the username: take the text field just before the
    // first password field.
    if (usernames.isEmpty() && passwords.isNotEmpty()) {
        val first = ordered.indexOfFirst { it.second == Kind.PASSWORD || it.second == Kind.NEW_PASSWORD }
        ordered.subList(0, first).lastOrNull { it.second == Kind.OTHER_TEXT }?.let { usernames += it.first }
    }
    val newPassword = ordered.any { it.second == Kind.NEW_PASSWORD } ||
        ordered.zipWithNext().any { (a, b) -> a.second == Kind.PASSWORD && b.second == Kind.PASSWORD } ||
        (passwords.isNotEmpty() && looksLikeSignUp(ordered))

    fun idsOf(kind: Kind): List<AutofillId> =
        ordered.filter { it.second == kind }.mapNotNull { it.first.autofillId }

    val cardFields = CardFields(
        holderIds = idsOf(Kind.CC_HOLDER),
        numberIds = idsOf(Kind.CC_NUMBER),
        expiryIds = idsOf(Kind.CC_EXPIRY),
        expiryMonthIds = idsOf(Kind.CC_EXP_MONTH),
        expiryYearIds = idsOf(Kind.CC_EXP_YEAR),
        cvcIds = idsOf(Kind.CC_CVC),
    )

    // Email nodes belong to identity ONLY when the form has no password field
    // OR already has other identity/address fields, while always remaining
    // strictly separated at delivery time (deliverLogin vs deliverIdentity).
    val emailIdentityIds = ordered
        .filter {
            it.second == Kind.ID_EMAIL ||
                (it.second == Kind.USERNAME && passwords.isEmpty() && isEmailNode(it.first))
        }
        .mapNotNull { it.first.autofillId }

    val identityFields = IdentityFields(
        fullNameIds = idsOf(Kind.ID_FULL_NAME),
        firstNameIds = idsOf(Kind.ID_FIRST_NAME),
        lastNameIds = idsOf(Kind.ID_LAST_NAME),
        emailIds = emailIdentityIds,
        phoneIds = idsOf(Kind.ID_PHONE),
        streetIds = idsOf(Kind.ID_STREET),
        cityIds = idsOf(Kind.ID_CITY),
        regionIds = idsOf(Kind.ID_REGION),
        postalCodeIds = idsOf(Kind.ID_POSTAL),
        countryIds = idsOf(Kind.ID_COUNTRY),
        birthDateIds = idsOf(Kind.ID_BDAY),
        companyIds = idsOf(Kind.ID_COMPANY),
        docNumberIds = idsOf(Kind.ID_DOC_NUMBER),
        docExpiryIds = idsOf(Kind.ID_DOC_EXPIRY),
    )

    // Only keep usernameIds when there is actually a login password or explicit username/email login field
    // (avoid classifying a checkout form's shipping email alone as a login form unless it has password or username hint).
    val effectiveUsernameIds = if (passwords.isNotEmpty() || otps.isNotEmpty()) {
        usernames.mapNotNull { it.autofillId }
    } else {
        ordered.filter { it.second == Kind.USERNAME }.mapNotNull { it.first.autofillId }
    }

    val passwordIds = passwords.mapNotNull { it.autofillId }
    val otpIds = otps.mapNotNull { it.autofillId }
    val hasStructured = effectiveUsernameIds.isNotEmpty() ||
        passwordIds.isNotEmpty() ||
        otpIds.isNotEmpty() ||
        !cardFields.isEmpty ||
        !identityFields.isEmpty
    val manualIds = if (manualRequest && !hasStructured) {
        listOfNotNull(focusedManualId ?: firstManualId)
    } else {
        emptyList()
    }
    return LoginForm(
        usernameIds = effectiveUsernameIds,
        passwordIds = passwordIds,
        otpIds = otpIds,
        newPassword = newPassword,
        webDomain = webDomain,
        webScheme = webScheme,
        packageName = packageName,
        trustedBrowser = trustedBrowser,
        conflictingWebDomain = conflicting,
        username = usernames.firstNotNullOfOrNull { it.textValue() },
        password = passwords.firstNotNullOfOrNull { it.textValue() },
        cards = cardFields,
        identity = identityFields,
        manualIds = manualIds,
    )
}

private fun isManualTextTarget(node: AssistStructure.ViewNode, kind: Kind): Boolean {
    val html = node.htmlInfo
    if (html != null) {
        val tag = html.tag?.lowercase() ?: return false
        if (tag == "textarea") return true
        if (tag != "input") return false
        val type = html.attributes
            ?.firstOrNull { it.first.equals("type", ignoreCase = true) }
            ?.second
            ?.lowercase()
            ?: "text"
        return type !in NON_TEXT_HTML_INPUT_TYPES
    }
    return kind != Kind.NONE || node.isFocused
}

private fun isEmailNode(node: AssistStructure.ViewNode): Boolean {
    val hints = node.autofillHints.orEmpty().map { it.lowercase() }
    if (hints.any { it == View.AUTOFILL_HINT_EMAIL_ADDRESS || it == "email" }) return true
    val htmlType = node.htmlInfo?.attributes?.firstOrNull { it.first.equals("type", true) }?.second
    if (htmlType.equals("email", true)) return true
    val ac = node.htmlInfo?.attributes?.firstOrNull { it.first.equals("autocomplete", true) }?.second
    if (ac.equals("email", true)) return true
    return false
}

/**
 * A lone password field next to a field for the person's name, or next to
 * three or more other text fields, is an account being made: a log-in form
 * never asks for those. Sign-up pages often have only one password field
 * and no `autocomplete` to say so.
 */
private fun looksLikeSignUp(fields: List<Pair<AssistStructure.ViewNode, Kind>>): Boolean {
    if (fields.any { (_, kind) ->
            kind == Kind.ID_FULL_NAME || kind == Kind.ID_FIRST_NAME || kind == Kind.ID_LAST_NAME
        }
    ) {
        return true
    }
    val text = fields.filter {
        it.second == Kind.USERNAME || it.second == Kind.ID_EMAIL || it.second == Kind.OTHER_TEXT
    }
    if (text.any { (node, kind) -> kind == Kind.OTHER_TEXT && labelsOf(node).any { PERSON_NAME_WORDS.containsMatchIn(it) } }) {
        return true
    }
    val nonLoginText = fields.count { (_, kind) ->
        kind == Kind.USERNAME ||
            kind == Kind.ID_EMAIL ||
            kind == Kind.ID_PHONE ||
            kind == Kind.ID_COMPANY ||
            kind == Kind.ID_BDAY ||
            kind == Kind.OTHER_TEXT
    }
    return nonLoginText >= 3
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
    hintKind(hints)?.let { return it }
    if (hints.any { it in USERNAME_HINTS }) {
        return if (hints.any { it == View.AUTOFILL_HINT_EMAIL_ADDRESS || it == "email" }) {
            Kind.ID_EMAIL
        } else {
            Kind.USERNAME
        }
    }

    val html = node.htmlInfo
    if (html != null) {
        if (!html.tag.equals("input", ignoreCase = true)) return Kind.NONE
        val attrs = html.attributes.orEmpty().associate { it.first.lowercase() to (it.second ?: "") }
        val type = attrs["type"]?.lowercase() ?: "text"
        val autocomplete = attrs["autocomplete"]?.lowercase().orEmpty()
        val words = labelsOf(node)
        if (type == "hidden") return Kind.NONE
        autocompleteKind(autocomplete)?.let { return it }
        return when {
            "one-time-code" in autocomplete -> Kind.OTP
            type == "password" && "new-password" in autocomplete -> Kind.NEW_PASSWORD
            type == "password" && words.any { NEW_PASSWORD_WORDS.containsMatchIn(it) } -> Kind.NEW_PASSWORD
            type == "password" -> Kind.PASSWORD
            type == "email" -> Kind.ID_EMAIL
            type == "tel" -> classifyWords(words, default = Kind.ID_PHONE) ?: Kind.ID_PHONE
            type != "text" && type != "number" -> Kind.NONE
            words.any { OTP_WORDS.containsMatchIn(it) } -> Kind.OTP
            classifyWords(words) != null -> classifyWords(words)!!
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
            InputType.TYPE_TEXT_VARIATION_WEB_EMAIL_ADDRESS -> return Kind.ID_EMAIL
            InputType.TYPE_TEXT_VARIATION_POSTAL_ADDRESS -> return Kind.ID_STREET
            InputType.TYPE_TEXT_VARIATION_PERSON_NAME ->
                return classifyWords(words, default = Kind.ID_FULL_NAME) ?: Kind.ID_FULL_NAME
        }
    }
    if (input and InputType.TYPE_MASK_CLASS == InputType.TYPE_CLASS_PHONE) {
        return Kind.ID_PHONE
    }
    if (input and InputType.TYPE_MASK_CLASS == InputType.TYPE_CLASS_NUMBER) {
        if (input and InputType.TYPE_MASK_VARIATION == InputType.TYPE_NUMBER_VARIATION_PASSWORD) return Kind.PASSWORD
        if (words.any { OTP_WORDS.containsMatchIn(it) }) return Kind.OTP
        classifyWords(words)?.let { return it }
        return Kind.NONE
    }
    if (words.any { OTP_WORDS.containsMatchIn(it) }) return Kind.OTP
    classifyWords(words)?.let { return it }
    if (words.any { USERNAME_WORDS.containsMatchIn(it) }) return Kind.USERNAME
    return if (node.className?.contains("EditText") == true) Kind.OTHER_TEXT else Kind.NONE
}

private fun hintKind(hints: List<String>): Kind? {
    for (h in hints) {
        when (h) {
            View.AUTOFILL_HINT_CREDIT_CARD_NUMBER.lowercase(), "cc-number" -> return Kind.CC_NUMBER
            View.AUTOFILL_HINT_CREDIT_CARD_SECURITY_CODE.lowercase(), "cc-csc" -> return Kind.CC_CVC
            View.AUTOFILL_HINT_CREDIT_CARD_EXPIRATION_DATE.lowercase(), "cc-exp" -> return Kind.CC_EXPIRY
            View.AUTOFILL_HINT_CREDIT_CARD_EXPIRATION_MONTH.lowercase(), "cc-exp-month" -> return Kind.CC_EXP_MONTH
            View.AUTOFILL_HINT_CREDIT_CARD_EXPIRATION_YEAR.lowercase(), "cc-exp-year" -> return Kind.CC_EXP_YEAR
            "cc-name" -> return Kind.CC_HOLDER
            View.AUTOFILL_HINT_NAME.lowercase(), "name" -> return Kind.ID_FULL_NAME
            "given-name" -> return Kind.ID_FIRST_NAME
            "family-name" -> return Kind.ID_LAST_NAME
            View.AUTOFILL_HINT_PHONE.lowercase(), "tel" -> return Kind.ID_PHONE
            View.AUTOFILL_HINT_POSTAL_ADDRESS.lowercase(), "street-address", "address-line1" -> return Kind.ID_STREET
            "address-level2" -> return Kind.ID_CITY
            "address-level1" -> return Kind.ID_REGION
            View.AUTOFILL_HINT_POSTAL_CODE.lowercase(), "postal-code" -> return Kind.ID_POSTAL
            "country", "country-name" -> return Kind.ID_COUNTRY
            "bday" -> return Kind.ID_BDAY
            "organization" -> return Kind.ID_COMPANY
        }
    }
    return null
}

private fun autocompleteKind(ac: String): Kind? {
    val tokens = ac.split(' ').filter { it.isNotBlank() }
    for (t in tokens) {
        when (t) {
            "cc-name" -> return Kind.CC_HOLDER
            "cc-number" -> return Kind.CC_NUMBER
            "cc-exp" -> return Kind.CC_EXPIRY
            "cc-exp-month" -> return Kind.CC_EXP_MONTH
            "cc-exp-year" -> return Kind.CC_EXP_YEAR
            "cc-csc" -> return Kind.CC_CVC
            "name" -> return Kind.ID_FULL_NAME
            "given-name" -> return Kind.ID_FIRST_NAME
            "family-name" -> return Kind.ID_LAST_NAME
            "email" -> return Kind.ID_EMAIL
            "tel" -> return Kind.ID_PHONE
            "street-address", "address-line1" -> return Kind.ID_STREET
            "address-level2" -> return Kind.ID_CITY
            "address-level1" -> return Kind.ID_REGION
            "postal-code" -> return Kind.ID_POSTAL
            "country", "country-name" -> return Kind.ID_COUNTRY
            "bday" -> return Kind.ID_BDAY
            "organization" -> return Kind.ID_COMPANY
        }
    }
    return null
}

private fun classifyWords(words: List<String>, default: Kind? = null): Kind? = when {
    words.any { CC_NUMBER_WORDS.containsMatchIn(it) } -> Kind.CC_NUMBER
    words.any { CC_CVC_WORDS.containsMatchIn(it) } -> Kind.CC_CVC
    words.any { CC_EXPIRY_WORDS.containsMatchIn(it) } -> Kind.CC_EXPIRY
    words.any { CC_HOLDER_WORDS.containsMatchIn(it) } -> Kind.CC_HOLDER
    words.any { DOC_NUMBER_WORDS.containsMatchIn(it) } -> Kind.ID_DOC_NUMBER
    words.any { FIRST_NAME_WORDS.containsMatchIn(it) } -> Kind.ID_FIRST_NAME
    words.any { LAST_NAME_WORDS.containsMatchIn(it) } -> Kind.ID_LAST_NAME
    words.any { FULL_NAME_WORDS.containsMatchIn(it) } -> Kind.ID_FULL_NAME
    words.any { PHONE_WORDS.containsMatchIn(it) } -> Kind.ID_PHONE
    words.any { STREET_WORDS.containsMatchIn(it) } -> Kind.ID_STREET
    words.any { CITY_WORDS.containsMatchIn(it) } -> Kind.ID_CITY
    words.any { REGION_WORDS.containsMatchIn(it) } -> Kind.ID_REGION
    words.any { POSTAL_WORDS.containsMatchIn(it) } -> Kind.ID_POSTAL
    words.any { COUNTRY_WORDS.containsMatchIn(it) } -> Kind.ID_COUNTRY
    words.any { BDAY_WORDS.containsMatchIn(it) } -> Kind.ID_BDAY
    words.any { COMPANY_WORDS.containsMatchIn(it) } -> Kind.ID_COMPANY
    else -> default
}
