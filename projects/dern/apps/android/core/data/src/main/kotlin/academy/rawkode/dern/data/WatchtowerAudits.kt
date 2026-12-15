package academy.rawkode.dern.data

import academy.rawkode.dern.core.WatchtowerReportInfo

/**
 * What the Watchtower screen reads and changes. [DernRepository]
 * implements it; the screen's tests use a fake.
 *
 * Rust owns the breach check (design D2): the user's choice is sealed in
 * the keyring, per device, and off until they turn it on. An audit asks
 * Have I Been Pwned only when that sealed choice allows it, so no flag
 * from Kotlin can send a hash prefix the user did not agree to.
 */
interface WatchtowerAudits {
    /** Whether the online breach check is on for this device, as Rust says: off until the user turns it on. */
    suspend fun watchtowerBreachCheckEnabled(): Boolean

    /** Turns the online breach check on or off for this device; Rust seals the choice. */
    suspend fun setWatchtowerBreachCheckEnabled(enabled: Boolean)

    /** Audits the vaults, with the breach check only when the sealed choice allows it. */
    suspend fun runWatchtower(includeArchived: Boolean): WatchtowerReportInfo

    /** Dismisses ([dismiss]) or restores a finding, synced across the account's devices. */
    suspend fun dismissWatchtowerAlert(dismissalId: String, dismiss: Boolean)
}
