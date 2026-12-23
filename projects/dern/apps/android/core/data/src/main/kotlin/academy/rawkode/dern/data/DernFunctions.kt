package academy.rawkode.dern.data

import academy.rawkode.dern.core.DernBackupHeaderInfo
import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.QrMatrix
import academy.rawkode.dern.core.SessionPolicyLimits
import academy.rawkode.dern.core.TotpCode

/**
 * The free functions of the bindings the app uses. The repository calls
 * them through this interface, off the main thread like every client call,
 * and tests replace it.
 */
interface DernFunctions {
    /** The current code for an `otpauth://` URI or base32 secret. */
    @Throws(DernException::class)
    fun totpNow(totp: String): TotpCode

    /** The secret normalised, or a failure when it is not a valid TOTP secret. */
    @Throws(DernException::class)
    fun validateTotpSecret(totp: String): String

    /** Whether a field of [kind] is secret (Rust decides; unknown fields are secret). */
    fun isSecretField(kind: String, key: String): Boolean

    /** Whether a custom field of kind [fieldKind] on an item of [kind] is masked (Rust decides; an unknown one is). */
    fun isSecretCustomField(kind: String, fieldKind: String): Boolean

    /** The unencrypted header of a `.dern-backup`. */
    @Throws(DernException::class)
    fun inspectDernBackup(backupBytes: ByteArray): DernBackupHeaderInfo

    /** The range Rust clamps the session policy to. */
    fun sessionPolicyLimits(): SessionPolicyLimits

    /** [text] (a pairing ticket or a Shamir share) encoded as a QR module matrix. */
    @Throws(DernException::class)
    fun qrMatrix(text: String): QrMatrix

    /** How long a secret copy stays on the clipboard, in seconds: `dern-session`'s one value. */
    fun sensitiveClipboardTtlSeconds(): ULong
}

/** [DernFunctions] over the generated bindings. */
object BindingsFunctions : DernFunctions {
    override fun totpNow(totp: String): TotpCode = academy.rawkode.dern.core.totpNow(totp)

    override fun validateTotpSecret(totp: String): String =
        academy.rawkode.dern.core.validateTotpSecret(totp)

    override fun isSecretField(kind: String, key: String): Boolean =
        academy.rawkode.dern.core.isSecretField(kind, key)

    override fun isSecretCustomField(kind: String, fieldKind: String): Boolean =
        academy.rawkode.dern.core.isSecretCustomField(kind, fieldKind)

    override fun inspectDernBackup(backupBytes: ByteArray): DernBackupHeaderInfo =
        academy.rawkode.dern.core.inspectDernBackup(backupBytes)

    override fun sessionPolicyLimits(): SessionPolicyLimits =
        academy.rawkode.dern.core.sessionPolicyLimits()

    override fun qrMatrix(text: String): QrMatrix = academy.rawkode.dern.core.qrMatrix(text)

    override fun sensitiveClipboardTtlSeconds(): ULong =
        academy.rawkode.dern.core.sensitiveClipboardTtlSecs()
}
