package academy.rawkode.dern.feature.vaults

// Keys whose words, split at the capitals, would not read right.
private val NamedFields = mapOf(
    "totp" to "One-time password",
    "url" to "Website",
    "adminUrl" to "Admin address",
    "cvc" to "Security code",
    "pin" to "PIN",
    "iban" to "IBAN",
    "swiftBic" to "SWIFT / BIC",
    "ssid" to "Network name",
    "macAddress" to "MAC address",
    "sshKey" to "SSH key",
    "rpId" to "Website",
    "rpName" to "Website name",
    "userName" to "Username",
    "userDisplayName" to "Display name",
    "credentialId" to "Credential ID",
    "userHandle" to "User ID",
    "memberId" to "Member number",
    "birthDate" to "Date of birth",
    "postalCode" to "Postcode",
    "holder" to "Name on card",
    "expiry" to "Expires",
    "licenseKey" to "Licence key",
    "organization" to "Organisation",
    "dateOfBirth" to "Date of birth",
)

/** What a field is called on screen: "Admin password" for `adminPassword`, "PIN" for `pin`. */
fun fieldLabel(key: String): String = NamedFields[key] ?: key
    .replace(Regex("([a-z0-9])([A-Z])"), "$1 $2")
    .replace('_', ' ')
    .trim()
    .lowercase()
    .replaceFirstChar { it.uppercase() }

/** [fieldLabel] inside a sentence: "admin password", but still "PIN". */
internal fun fieldLabelInSentence(key: String): String {
    val label = fieldLabel(key)
    return if (label.drop(1).firstOrNull()?.isUpperCase() == true) label else label.replaceFirstChar { it.lowercase() }
}

// What people look for first, for items whose type Dern cannot read.
private val UsualOrder = listOf(
    "username", "user", "userName", "email", "password", "totp",
    "holder", "number", "expiry", "cvc", "firstName", "middleName", "lastName", "phone",
)

/**
 * [fields] in the order their type declares them ([declared]), then any
 * others, the usual ones first. Rust gives them by key, which puts a
 * password above the user name it goes with.
 */
internal fun orderedFields(fields: List<DetailField>, declared: List<String>): List<DetailField> {
    fun rank(order: List<String>, key: String) = order.indexOf(key).let { if (it < 0) order.size else it }
    // A code is used right after the password, wherever the type puts it.
    val order = if ("password" in declared && TOTP_FIELD in declared) {
        (declared - TOTP_FIELD).toMutableList().apply { add(indexOf("password") + 1, TOTP_FIELD) }
    } else {
        declared
    }
    return fields.sortedWith(compareBy({ rank(order, it.key) }, { rank(UsualOrder, it.key) }))
}

/** What a URL's match [mode] means, or `null` for the usual one, which needs no words. */
internal fun matchModeNote(mode: String): String? = if (mode == URL_MATCH_MODES.first()) null else matchModeLabel(mode)

/** What a URL's match [mode] is called on screen. */
internal fun matchModeLabel(mode: String): String = when (mode) {
    "domain" -> "Whole website"
    "host" -> "This host only"
    "exact" -> "Exact address"
    "startsWith" -> "Starts with"
    "never" -> "Never fill"
    else -> mode
}

/**
 * The title of the section an import adds, so that importing again updates
 * the item instead of adding a copy. Nothing in it is for the user.
 */
private const val IMPORT_SOURCE_SECTION = "Import Source"

/** Whether the section titled [title] is Dern's own bookkeeping: kept with the item, not shown. */
internal fun isInternalSection(title: String): Boolean = title == IMPORT_SOURCE_SECTION
