package academy.rawkode.dern.recovery

import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.qr.QrMatrix

/** One share of a split: its one-based [index] and the `dern-share:` text, a secret. */
class RecoveryShare(val index: Int, val encoded: String) {
    override fun toString(): String = "RecoveryShare($index, <redacted>)"
}

/**
 * The shares of one split. [fingerprint] is the start of the salted
 * commitment every share of the split carries; it tells splits apart and
 * reveals nothing about the secret.
 */
class SplitShares(val threshold: Int, val total: Int, val fingerprint: String, val shares: List<RecoveryShare>) {
    override fun toString(): String = "SplitShares($threshold of $total, $fingerprint)"
}

/** A secret recovered from [sharesUsed] shares of a split that needed [threshold]. */
class RecoveredSecret(val secret: String, val threshold: Int, val sharesUsed: Int) {
    override fun toString(): String = "RecoveredSecret(<redacted>, $threshold, $sharesUsed)"
}

/**
 * What the recovery shares screen needs. Rust does all of it (design-core
 * WP-C7): Kotlin implements no Shamir arithmetic and no QR encoder. Every
 * result carries a secret, so each call fails with `DernFailure.Locked`
 * rather than return after a lock.
 */
interface RecoveryShares {
    /** Splits [secret] (wiped here) into [total] shares, any [threshold] of which recover it. */
    suspend fun split(secret: SecretInput, threshold: Int, total: Int): SplitShares

    /** Recovers the secret from [pasted] (wiped here): `dern-share:` texts, one per line. */
    suspend fun recover(pasted: SecretInput): RecoveredSecret

    /** [share] as a QR module matrix, for the screen to draw. */
    suspend fun qrMatrix(share: String): QrMatrix
}

/** The number of commitment hex digits shown to tell splits apart. */
internal const val FINGERPRINT_LENGTH = 16

/** [RecoveryShares] over the repository's Rust calls. */
class RepositoryRecoveryShares(private val repository: DernRepository) : RecoveryShares {
    override suspend fun split(secret: SecretInput, threshold: Int, total: Int): SplitShares {
        val split = repository.splitRecoveryShares(secret, threshold, total)
        return SplitShares(
            threshold = split.threshold.toInt(),
            total = split.total.toInt(),
            fingerprint = split.commitmentHex.take(FINGERPRINT_LENGTH),
            shares = split.shares.map { RecoveryShare(it.index.toInt(), it.encoded) },
        )
    }

    override suspend fun recover(pasted: SecretInput): RecoveredSecret {
        val recovered = repository.recoverSecretFromShares(pasted)
        return RecoveredSecret(recovered.secret, recovered.threshold.toInt(), recovered.sharesUsed.toInt())
    }

    override suspend fun qrMatrix(share: String): QrMatrix {
        val matrix = repository.qrMatrix(share)
        return QrMatrix(matrix.width.toInt(), matrix.modules.toBooleanArray())
    }
}

/**
 * Copies a share or a recovered secret: always as a secret, through Rust's
 * clipboard policy (sensitive, wiped after Rust's TTL and on lock). The
 * recovered secret uses the Shamir kind too: every secret kind gets the
 * same policy, and none fits it better.
 */
internal suspend fun SensitiveClipboard.copyRecoverySecret(value: String) =
    copySecret(SecretCopyKind.SHAMIR_SHARE, value)
