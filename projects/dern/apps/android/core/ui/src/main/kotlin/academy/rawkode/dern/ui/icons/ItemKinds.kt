package academy.rawkode.dern.ui.icons

import androidx.compose.ui.graphics.vector.ImageVector

/**
 * The icon of an item of [kind], such as `#CreditCard`. A type a vault
 * defines itself gets the general one.
 */
fun itemKindIcon(kind: String): ImageVector = when (kind) {
    "#Login" -> DernIcons.Key
    "#SsoLogin" -> DernIcons.Login
    "#Note" -> DernIcons.Note
    "#Secret" -> DernIcons.Lock
    "#ApiKey" -> DernIcons.Api
    "#Database" -> DernIcons.Storage
    "#SshKey" -> DernIcons.Terminal
    "#CreditCard" -> DernIcons.CreditCard
    "#Passport" -> DernIcons.Passport
    "#DrivingLicence" -> DernIcons.Car
    "#Passkey" -> DernIcons.Fingerprint
    "#BankAccount" -> DernIcons.Bank
    "#CryptoWallet" -> DernIcons.Wallet
    "#SoftwareLicense" -> DernIcons.License
    "#Identity" -> DernIcons.Person
    "#Server" -> DernIcons.Server
    "#WirelessRouter" -> DernIcons.Wifi
    "#MedicalRecord" -> DernIcons.Medical
    "#Membership" -> DernIcons.Membership
    "#Document" -> DernIcons.Document
    "#Env" -> DernIcons.Code
    else -> DernIcons.Category
}

/** What an item of [kind] is called on screen: "Bank account" for `#BankAccount`. */
fun itemKindLabel(kind: String): String = when (kind) {
    "#SsoLogin" -> "Linked sign-in"
    "#Note" -> "Secure note"
    "#ApiKey" -> "API key"
    "#SshKey" -> "SSH key"
    "#Env" -> "Environment variables"
    "#CreditCard" -> "Payment card"
    "#SoftwareLicense" -> "Software licence"
    "#WirelessRouter" -> "Wi-Fi network"
    else -> kind.removePrefix("#")
        .replace(Regex("([a-z0-9])([A-Z])"), "$1 $2")
        .lowercase()
        .replaceFirstChar { it.uppercase() }
}

/** What the items of [kind] are called together, on a filter: "Bank accounts", but "Cards". */
fun itemKindFilterLabel(kind: String): String = when (kind) {
    "#Note" -> "Notes"
    "#CreditCard" -> "Cards"
    "#WirelessRouter" -> "Wi-Fi"
    "#Identity" -> "Identities"
    "#Env" -> itemKindLabel(kind)
    else -> itemKindLabel(kind) + "s"
}

/** The built-in kinds, in the order their tile colours are given out. */
internal val ITEM_KINDS = listOf(
    "#Login",
    "#SsoLogin",
    "#Note",
    "#Secret",
    "#ApiKey",
    "#Database",
    "#SshKey",
    "#CreditCard",
    "#Passport",
    "#DrivingLicence",
    "#Passkey",
    "#BankAccount",
    "#CryptoWallet",
    "#SoftwareLicense",
    "#Identity",
    "#Server",
    "#WirelessRouter",
    "#MedicalRecord",
    "#Membership",
    "#Document",
    "#Env",
)
