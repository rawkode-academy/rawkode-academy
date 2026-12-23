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

/**
 * The page an app says it shows, when Dern does not have it built in as a
 * browser. Nothing is matched, shown or saved for it unless the user trusts
 * the app ([LoginForm.believingPage]).
 */
data class ClaimedPage(
    val webDomain: String,
    val webScheme: String?,
    val title: String? = null,
)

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
    /** Focused visible text target for explicit `FillRequest.FLAG_MANUAL_REQUEST` when the field is unrecognised. */
    val manualIds: List<AutofillId> = emptyList(),
    val pageTitle: String? = null,
    /** What an app that is not a built-in browser says it shows; never both this and [webDomain]. */
    val claimedPage: ClaimedPage? = null,
    /** The app is a browser only because the user trusts it. */
    val chosenByUser: Boolean = false,
) {
    /** The page as the app names it, believed or not: Rust decides at the release. */
    val reportedDomain get() = webDomain ?: claimedPage?.webDomain
    val reportedScheme get() = if (webDomain != null) webScheme else claimedPage?.webScheme
    val reportedTitle get() = if (webDomain != null) pageTitle else claimedPage?.title

    /** This form for an app the user trusts: the page it names is where it is. */
    fun believingPage(): LoginForm = copy(
        webDomain = claimedPage?.webDomain,
        webScheme = claimedPage?.webScheme,
        pageTitle = claimedPage?.title,
        trustedBrowser = true,
        claimedPage = null,
        chosenByUser = true,
    )

    val usernameOnly get() = usernameIds.isNotEmpty() && passwordIds.isEmpty() && otpIds.isEmpty()
    val canCreateLogin get() = passwordIds.isNotEmpty() || usernameIds.isNotEmpty()
    val hasLogin get() = canCreateLogin || otpIds.isNotEmpty()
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

private val LOGIN_LABEL = Regex("(?i)user[ _-]?name|e-?mail or (phone|mobile)|phone or e-?mail")
private val USERNAME_WORDS = Regex("(?i)user|e-?mail|login|account|identifier")
private val OTP_WORDS = Regex("(?i)one.?time|otp|totp|2fa|mfa|two.?factor|verification.?code|auth.?code")
private val NEW_PASSWORD_WORDS = Regex("(?i)new.?pass|confirm|sign.?up|register|create")
private val PASSWORD_HINTS = setOf(View.AUTOFILL_HINT_PASSWORD, "current-password", "password")
private val NEW_PASSWORD_HINTS = setOf("new-password", "newpassword")
private val OTP_HINTS = setOf("one-time-code", "smsotpcode", "otp", "2facode")
/** Smaller fields are treated as hidden: real inputs are far larger. */
private const val MIN_FIELD_SIDE_PX = 8

private val HIDDEN_CSS_PATTERN = Regex("(?i)(display\\s*:\\s*none|visibility\\s*:\\s*hidden)")

private val CC_NUMBER_WORDS = Regex("(?i)card.?(number|num|no\\b)|cc.?num|credit.?card.?num|debit.?card")
private val CC_HOLDER_WORDS = Regex("(?i)card.?holder|name.?on.?card|cc.?name")
private val CC_MONTH_WORDS = Regex("(?i)exp(iry|iration)?.?(month|mm)")
private val CC_YEAR_WORDS = Regex("(?i)exp(iry|iration)?.?(year|yy)")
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

internal enum class Kind {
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
 * `View.GONE`, `View.INVISIBLE`, tiny (under 8 px a side), horizontally
 * off-screen and above-the-page views are excluded, so a page cannot collect
 * fields it hides. Fields below the fold stay, since the user can scroll to
 * them. Identity fields are further limited to those within one window
 * height of the focused field, so a page cannot gather identity details
 * through inputs it keeps far from the one the user is filling (a page can
 * still hide fields with stylesheet opacity or clipping, which the structure
 * does not report, so the identity sheet also lists what it will fill).
 * [LoginForm.webDomain] and [LoginForm.webScheme] are accepted ONLY from
 * verified built-in browsers and rejected if conflicting origins appear across
 * windows or nodes. What any other app names is kept apart, as
 * [LoginForm.claimedPage], and dropped when it names more than one page.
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
    var documentTitle: String? = null
    var windowTitle: String? = null
    val seenDomains = LinkedHashSet<String>()
    val seenSchemes = LinkedHashSet<String>()
    var focusedManualId: AutofillId? = null
    var firstManualId: AutofillId? = null
    // Unscrolled top of each kept field, and of the focused field with the
    // height of its window, to keep identity fills near the focused field.
    val documentTops = HashMap<AutofillId, Int>()
    var focusedDocumentTop: Int? = null
    var focusedWindowHeight = 0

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

    fun visit(
        node: AssistStructure.ViewNode,
        ancestorHidden: Boolean,
        parentLeft: Int,
        parentDocumentTop: Int,
        windowWidth: Int,
        windowHeight: Int,
    ) {
        val absoluteLeft = parentLeft + node.left
        // Scrolling never moves content above its origin, so a field whose
        // unscrolled position ends above the window (`top: -9999px`) cannot
        // be reached by the user.
        val documentTop = parentDocumentTop + node.top
        if (documentTitle == null) {
            val html = node.htmlInfo
            val candidate = when (html?.tag?.lowercase()) {
                "title" -> node.text
                "html", "#document" -> html.attributes?.firstOrNull {
                    it.first.equals("title", ignoreCase = true)
                }?.second ?: node.contentDescription
                else -> if (node.className == "android.webkit.WebView") node.contentDescription else null
            }
            documentTitle = cleanPageTitle(candidate?.toString())
        }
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
            val hasBounds = allowHidden ||
                fieldIsVisibleOnScreen(absoluteLeft, documentTop, node.width, node.height, windowWidth)
            if (hasBounds) {
                node.autofillId?.let { documentTops[it] = documentTop }
                if (node.isFocused && focusedDocumentTop == null) {
                    focusedDocumentTop = documentTop
                    focusedWindowHeight = windowHeight
                }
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
            visit(
                node.getChildAt(i),
                selfHidden,
                absoluteLeft - node.scrollX,
                documentTop,
                windowWidth,
                windowHeight,
            )
        }
    }

    for (i in 0 until structure.windowNodeCount) {
        val window = structure.getWindowNodeAt(i)
        if (structure.windowNodeCount == 1) {
            windowTitle = cleanPageTitle(window.title?.toString())
        }
        visit(
            window.rootViewNode,
            ancestorHidden = false,
            parentLeft = 0,
            parentDocumentTop = 0,
            windowWidth = window.width,
            windowHeight = window.height,
        )
    }

    val page = claimedPage(seenDomains, seenSchemes, documentTitle ?: windowTitle)
    val conflicting = trustedBrowser && (seenDomains.size > 1 || seenSchemes.size > 1)
    val webDomain = page?.webDomain?.takeIf { trustedBrowser }
    val webScheme = page?.webScheme?.takeIf { trustedBrowser }

    val passwords = ordered.filter { it.second == Kind.PASSWORD || it.second == Kind.NEW_PASSWORD }.map { it.first }
    val usernames = ordered.filter { it.second == Kind.USERNAME || it.second == Kind.ID_EMAIL }.map { it.first }.toMutableList()
    val otps = ordered.filter { it.second == Kind.OTP }.map { it.first }
    if (usernames.isEmpty() && passwords.isNotEmpty()) {
        val first = ordered.indexOfFirst { it.second == Kind.PASSWORD || it.second == Kind.NEW_PASSWORD }
        ordered.subList(0, first).lastOrNull { it.second == Kind.OTHER_TEXT }?.let { usernames += it.first }
    }
    val newPassword = ordered.any { it.second == Kind.NEW_PASSWORD } ||
        ordered.zipWithNext().any { (a, b) -> a.second == Kind.PASSWORD && b.second == Kind.PASSWORD }

    fun idsOf(kind: Kind): List<AutofillId> =
        ordered.filter { it.second == kind }.mapNotNull { it.first.autofillId }

    val focusedTop = focusedDocumentTop
    fun nearFocus(id: AutofillId): Boolean =
        allowHidden || focusedTop == null ||
            fieldIsNearFocus(documentTops[id], focusedTop, focusedWindowHeight)

    fun identityIdsOf(kind: Kind): List<AutofillId> = idsOf(kind).filter(::nearFocus)

    val cardFields = CardFields(
        holderIds = idsOf(Kind.CC_HOLDER),
        numberIds = idsOf(Kind.CC_NUMBER),
        expiryIds = idsOf(Kind.CC_EXPIRY),
        expiryMonthIds = idsOf(Kind.CC_EXP_MONTH),
        expiryYearIds = idsOf(Kind.CC_EXP_YEAR),
        cvcIds = idsOf(Kind.CC_CVC),
    )

    val emailIdentityIds = ordered
        .filter {
            it.second == Kind.ID_EMAIL ||
                (it.second == Kind.USERNAME && passwords.isEmpty() && isEmailNode(it.first))
        }
        .mapNotNull { it.first.autofillId }
        .filter(::nearFocus)

    val identityFields = IdentityFields(
        fullNameIds = identityIdsOf(Kind.ID_FULL_NAME),
        firstNameIds = identityIdsOf(Kind.ID_FIRST_NAME),
        lastNameIds = identityIdsOf(Kind.ID_LAST_NAME),
        emailIds = emailIdentityIds,
        phoneIds = identityIdsOf(Kind.ID_PHONE),
        streetIds = identityIdsOf(Kind.ID_STREET),
        cityIds = identityIdsOf(Kind.ID_CITY),
        regionIds = identityIdsOf(Kind.ID_REGION),
        postalCodeIds = identityIdsOf(Kind.ID_POSTAL),
        countryIds = identityIdsOf(Kind.ID_COUNTRY),
        birthDateIds = identityIdsOf(Kind.ID_BDAY),
        companyIds = identityIdsOf(Kind.ID_COMPANY),
        docNumberIds = identityIdsOf(Kind.ID_DOC_NUMBER),
        docExpiryIds = identityIdsOf(Kind.ID_DOC_EXPIRY),
    )

    // A standalone email can start a multi-step login. Keep checkout emails
    // available to identities without treating the whole checkout as a login.
    val effectiveUsernameIds = if (includeEmailAsUsername(ordered.map { it.second })) {
        usernames.mapNotNull { it.autofillId }
    } else {
        ordered.filter { it.second == Kind.USERNAME }.mapNotNull { it.first.autofillId }
    }

    val passwordIds = passwords.mapNotNull { it.autofillId }
    val otpIds = otps.mapNotNull { it.autofillId }
    val form = LoginForm(
        usernameIds = effectiveUsernameIds,
        passwordIds = passwordIds,
        otpIds = otpIds,
        newPassword = newPassword,
        pageTitle = page?.title?.takeIf { trustedBrowser },
        claimedPage = page?.takeIf { !trustedBrowser },
        webDomain = webDomain,
        webScheme = webScheme,
        packageName = packageName,
        trustedBrowser = trustedBrowser,
        conflictingWebDomain = conflicting,
        username = usernames.firstNotNullOfOrNull { it.textValue() },
        password = passwords.firstNotNullOfOrNull { it.textValue() },
        cards = cardFields,
        identity = identityFields,
    )
    if (!manualRequest) return form
    // A manual request can target an unrecognised field next to known ones.
    val target = focusedManualId ?: firstManualId?.takeIf { form.isEmpty } ?: return form
    if (target in form.allIds) return form
    return form.copy(
        usernameIds = emptyList(),
        passwordIds = emptyList(),
        otpIds = emptyList(),
        newPassword = false,
        username = null,
        password = null,
        cards = CardFields(),
        identity = IdentityFields(),
        manualIds = listOf(target),
    )
}

/**
 * The one page named by [domains] and [schemes], or null when they name none
 * or more than one. A [title] that only repeats the domain is dropped.
 */
internal fun claimedPage(domains: Set<String>, schemes: Set<String>, title: String?): ClaimedPage? {
    if (domains.size != 1 || schemes.size > 1) return null
    val domain = domains.first()
    return ClaimedPage(domain, schemes.firstOrNull(), title?.takeIf { !it.equals(domain, ignoreCase = true) })
}

/**
 * Whether a field at [absoluteLeft] (window coordinates) and [documentTop]
 * (window coordinates, ignoring scrolling) of [width] by [height] pixels can
 * be seen: at least [MIN_FIELD_SIDE_PX] a side, not pushed out of the window
 * sideways (the `left: -9999px` trick) and not placed above the page, where
 * no scrolling reaches it (`top: -9999px`). An unknown window width (zero)
 * skips the right-hand check.
 */
internal fun fieldIsVisibleOnScreen(
    absoluteLeft: Int,
    documentTop: Int,
    width: Int,
    height: Int,
    windowWidth: Int,
): Boolean {
    if (width < MIN_FIELD_SIDE_PX || height < MIN_FIELD_SIDE_PX) return false
    if (absoluteLeft + width <= 0) return false
    if (windowWidth > 0 && absoluteLeft >= windowWidth) return false
    if (documentTop + height <= 0) return false
    return true
}

/**
 * Whether a field whose unscrolled top is [fieldTop] lies within one window
 * height ([windowHeight]) of the focused field at [focusedTop]. A field with
 * no known position is dropped; an unknown window height (zero) keeps every
 * field.
 */
internal fun fieldIsNearFocus(fieldTop: Int?, focusedTop: Int, windowHeight: Int): Boolean {
    if (windowHeight <= 0) return true
    if (fieldTop == null) return false
    return kotlin.math.abs(fieldTop - focusedTop) <= windowHeight
}

internal fun includeEmailAsUsername(fields: List<Kind>): Boolean =
    fields.filterNot { it == Kind.OTHER_TEXT || it == Kind.NONE }.singleOrNull() == Kind.ID_EMAIL ||
        fields.any { it == Kind.PASSWORD || it == Kind.NEW_PASSWORD || it == Kind.OTP }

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
    if (hints.any { it == View.AUTOFILL_HINT_EMAIL_ADDRESS.lowercase() || it == "email" }) return true
    val htmlType = node.htmlInfo?.attributes?.firstOrNull { it.first.equals("type", true) }?.second
    if (htmlType.equals("email", true)) return true
    val ac = node.htmlInfo?.attributes?.firstOrNull { it.first.equals("autocomplete", true) }?.second
    if (ac.equals("email", true)) return true
    return false
}

private fun AssistStructure.ViewNode.textValue(): String? =
    autofillValue?.takeIf { it.isText }?.textValue?.toString()?.takeIf { it.isNotEmpty() }

private fun kindOf(node: AssistStructure.ViewNode): Kind {
    val hints = node.autofillHints.orEmpty().map { it.lowercase() }
    if (hints.any { it in NEW_PASSWORD_HINTS }) return Kind.NEW_PASSWORD
    if (hints.any { it in PASSWORD_HINTS }) return Kind.PASSWORD
    if (hints.any { it in OTP_HINTS }) return Kind.OTP
    hintKind(hints)?.let { return it }
    val html = node.htmlInfo
    if (html != null) {
        if (!html.tag.equals("input", true) && !html.tag.equals("textarea", true)) return Kind.NONE
        val attrs = html.attributes.orEmpty().associate { it.first.lowercase() to (it.second ?: "") }
        val type = attrs["type"]?.lowercase() ?: "text"
        val autocomplete = attrs["autocomplete"]?.lowercase().orEmpty()
        val words = listOf("name", "id", "autocomplete", "placeholder", "aria-label")
            .map { attrs[it].orEmpty() } + listOfNotNull(node.hint?.toString(), node.idEntry, node.contentDescription?.toString())
        if (type == "hidden") return Kind.NONE
        hintKind(autocomplete.split(' '))?.let { return it }
        return when {
            "one-time-code" in autocomplete -> Kind.OTP
            type == "password" && "new-password" in autocomplete -> Kind.NEW_PASSWORD
            type == "password" && words.any { NEW_PASSWORD_WORDS.containsMatchIn(it) } -> Kind.NEW_PASSWORD
            type == "password" -> Kind.PASSWORD
            type == "email" || attrs["inputmode"].equals("email", true) -> Kind.ID_EMAIL
            html.tag.equals("textarea", true) -> classifyWords(words) ?: Kind.NONE
            type == "tel" -> classifyWords(words, default = Kind.ID_PHONE) ?: Kind.ID_PHONE
            type != "text" && type != "number" -> Kind.NONE
            words.any { OTP_WORDS.containsMatchIn(it) } -> Kind.OTP
            classifyWords(words) != null -> classifyWords(words)!!
            type == "number" -> Kind.NONE
            words.any { USERNAME_WORDS.containsMatchIn(it) } -> Kind.USERNAME
            else -> Kind.OTHER_TEXT
        }
    }

    val words = listOfNotNull(node.idEntry, node.hint?.toString(), node.contentDescription?.toString())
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
        return classifyWords(words) ?: Kind.ID_PHONE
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

internal fun hintKind(hints: List<String>): Kind? {
    for (h in hints) {
        when (h.lowercase()) {
            "username", "user-name", "identifier", "newusername", "new-username" -> return Kind.USERNAME
            "emailaddress", "email-address", "email", "e-mail" -> return Kind.ID_EMAIL
            View.AUTOFILL_HINT_CREDIT_CARD_NUMBER.lowercase(), "cc-number" -> return Kind.CC_NUMBER
            View.AUTOFILL_HINT_CREDIT_CARD_SECURITY_CODE.lowercase(), "cc-csc" -> return Kind.CC_CVC
            View.AUTOFILL_HINT_CREDIT_CARD_EXPIRATION_DATE.lowercase(), "cc-exp" -> return Kind.CC_EXPIRY
            View.AUTOFILL_HINT_CREDIT_CARD_EXPIRATION_MONTH.lowercase(), "cc-exp-month" -> return Kind.CC_EXP_MONTH
            View.AUTOFILL_HINT_CREDIT_CARD_EXPIRATION_YEAR.lowercase(), "cc-exp-year" -> return Kind.CC_EXP_YEAR
            "creditcardname", "cardholdername", "cc-name" -> return Kind.CC_HOLDER
            View.AUTOFILL_HINT_NAME.lowercase(), "personname" -> return Kind.ID_FULL_NAME
            "personnamegiven", "persongivenname", "given-name" -> return Kind.ID_FIRST_NAME
            "personnamefamily", "personfamilyname", "family-name" -> return Kind.ID_LAST_NAME
            View.AUTOFILL_HINT_PHONE.lowercase(), "phonenumber",
            "phonenumbernational", "phonenational", "tel-national", "tel" -> return Kind.ID_PHONE
            View.AUTOFILL_HINT_POSTAL_ADDRESS.lowercase(), "postaladdressstreetaddress",
            "streetaddress", "street-address", "address-line1" -> return Kind.ID_STREET
            "postaladdresslocality", "addresslocality", "address-level2" -> return Kind.ID_CITY
            "postaladdressregion", "addressregion", "address-level1" -> return Kind.ID_REGION
            View.AUTOFILL_HINT_POSTAL_CODE.lowercase(), "postal-code" -> return Kind.ID_POSTAL
            "postaladdresscountry", "addresscountry", "country", "country-name" -> return Kind.ID_COUNTRY
            "bday" -> return Kind.ID_BDAY
            "organization" -> return Kind.ID_COMPANY
        }
    }
    return null
}

internal fun classifyWords(words: List<String>, default: Kind? = null): Kind? = when {
    words.any { CC_NUMBER_WORDS.containsMatchIn(it) } -> Kind.CC_NUMBER
    words.any { CC_CVC_WORDS.containsMatchIn(it) } -> Kind.CC_CVC
    words.any { CC_MONTH_WORDS.containsMatchIn(it) } -> Kind.CC_EXP_MONTH
    words.any { CC_YEAR_WORDS.containsMatchIn(it) } -> Kind.CC_EXP_YEAR
    words.any { CC_EXPIRY_WORDS.containsMatchIn(it) } -> Kind.CC_EXPIRY
    words.any { CC_HOLDER_WORDS.containsMatchIn(it) } -> Kind.CC_HOLDER
    words.any { DOC_NUMBER_WORDS.containsMatchIn(it) } -> Kind.ID_DOC_NUMBER
    words.any { it.equals("email", true) || it.equals("emailAddress", true) } -> Kind.ID_EMAIL
    words.any { LOGIN_LABEL.containsMatchIn(it) } -> Kind.USERNAME
    words.any { FIRST_NAME_WORDS.containsMatchIn(it) } -> Kind.ID_FIRST_NAME
    words.any { LAST_NAME_WORDS.containsMatchIn(it) } -> Kind.ID_LAST_NAME
    words.any { it.equals("name", true) || FULL_NAME_WORDS.containsMatchIn(it) } -> Kind.ID_FULL_NAME
    words.any { PHONE_WORDS.containsMatchIn(it) } -> Kind.ID_PHONE
    words.any { it.equals("address", true) || STREET_WORDS.containsMatchIn(it) } -> Kind.ID_STREET
    words.any { CITY_WORDS.containsMatchIn(it) } -> Kind.ID_CITY
    words.any { REGION_WORDS.containsMatchIn(it) } -> Kind.ID_REGION
    words.any { POSTAL_WORDS.containsMatchIn(it) } -> Kind.ID_POSTAL
    words.any { COUNTRY_WORDS.containsMatchIn(it) } -> Kind.ID_COUNTRY
    words.any { BDAY_WORDS.containsMatchIn(it) } -> Kind.ID_BDAY
    words.any { COMPANY_WORDS.containsMatchIn(it) } -> Kind.ID_COMPANY
    else -> default
}
