package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.SearchItemSummary

/** Something of an item that a list copies without opening it. [label] names it on the button. */
sealed interface QuickCopy {
    val label: String

    /** The field [key]: Rust reads its value and decides how long it stays on the clipboard. */
    data class Field(val key: String, override val label: String) : QuickCopy

    /** The user name the list shows. */
    data object Username : QuickCopy {
        override val label = "Username"
    }

    /** The one-time code of this moment. */
    data object Code : QuickCopy {
        override val label = "Code"
    }
}

/** What people need [kind] for: the first field is the one a list copies with one tap. */
private fun quickFields(kind: String): List<QuickCopy.Field> = when (kind) {
    "#Login", "#Database", "#WirelessRouter" -> listOf(QuickCopy.Field("password", "Password"))
    "#CreditCard" -> listOf(
        QuickCopy.Field("number", "Card number"),
        QuickCopy.Field("expiry", "Expiry"),
        QuickCopy.Field("cvc", "CVC"),
    )
    "#Secret" -> listOf(QuickCopy.Field("value", "Secret"))
    "#ApiKey" -> listOf(QuickCopy.Field("key", "Key"))
    "#BankAccount" -> listOf(QuickCopy.Field("accountNumber", "Account number"))
    "#SoftwareLicense" -> listOf(QuickCopy.Field("licenseKey", "Licence key"))
    "#Membership" -> listOf(QuickCopy.Field("memberId", "Member number"))
    else -> emptyList()
}

/** The field a row's copy button copies, or `null` when its type has no obvious one. */
internal val SearchItemSummary.mainCopy: QuickCopy.Field?
    get() = quickFields(kind).firstOrNull()

/** Everything the best match of a search offers to copy, at most three. */
internal val SearchItemSummary.quickCopies: List<QuickCopy>
    get() = buildList {
        addAll(quickFields(kind))
        if (username != null) add(QuickCopy.Username)
        if (hasTotp) add(QuickCopy.Code)
    }.take(MAX_QUICK_COPIES)

private const val MAX_QUICK_COPIES = 3
