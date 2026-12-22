package academy.rawkode.dern.transfer

import academy.rawkode.dern.core.ImportApplyResult
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.security.SecretInput
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.launch
import java.nio.CharBuffer
import java.nio.charset.CodingErrorAction
import java.time.LocalDate
import java.time.format.DateTimeFormatter

/** Shown for a failure that is not a [DernFailure]; its own message may quote secrets. */
internal const val GENERIC_FAILURE_TEXT = "Something went wrong. Try again."

/** The text to show for [failure]: a [DernFailure]'s user-safe text, never a raw exception message. */
internal fun failureMessage(failure: Throwable): String =
    (failure as? DernFailure)?.userMessage ?: GENERIC_FAILURE_TEXT

/**
 * Runs [onLocked] on the main thread whenever Dern locks after this view
 * model was created. The session store clears transfer view models on a
 * lock as well; this drops their state even before that.
 */
internal fun ViewModel.onEveryLock(lock: LockController, onLocked: () -> Unit) {
    var seen = lock.lockEpoch.value
    viewModelScope.launch {
        lock.lockEpoch.collect { epoch ->
            if (epoch != seen) {
                seen = epoch
                onLocked()
            }
        }
    }
}

/** `YYYYMMDD`, for export file names. */
internal fun fileDate(today: LocalDate): String = today.format(DateTimeFormatter.BASIC_ISO_DATE)

/**
 * The characters as UTF-8 bytes, without passing through a `String`. The
 * characters are wiped, and so is the encoder's buffer.
 */
internal fun SecretInput.toUtf8(): ByteArray = use { characters ->
    val encoded = Charsets.UTF_8.newEncoder()
        .onMalformedInput(CodingErrorAction.REPLACE)
        .onUnmappableCharacter(CodingErrorAction.REPLACE)
        .encode(CharBuffer.wrap(characters))
    val bytes = ByteArray(encoded.remaining())
    encoded.get(bytes)
    if (encoded.hasArray()) encoded.array().fill(0)
    bytes
}

/** The [SecretInput] as the `String` UniFFI takes, or `null` when it is empty; wiped either way. */
internal fun SecretInput?.takeOptional(): String? {
    if (this == null) return null
    if (isEmpty) {
        wipe()
        return null
    }
    return use { String(it) }
}

/** What an import or restore wrote, as the screens show it. */
data class ImportResultSummary(
    val writtenItems: Int,
    val mergedItems: Int,
    val skippedItems: Int,
    val importedPasskeys: Int,
    val uploadedAttachments: Int,
    val createdVaults: List<String>,
    val warnings: List<String>,
) {
    /** One line for the result card. */
    val headline: String
        get() = buildString {
            append("Imported: $writtenItems written, $mergedItems merged, $skippedItems skipped")
            if (importedPasskeys > 0) append(", $importedPasskeys passkeys")
            if (uploadedAttachments > 0) append(", $uploadedAttachments attachments")
            if (createdVaults.isNotEmpty()) append(". New vaults: ${createdVaults.joinToString()}")
            append('.')
        }
}

/** How many warnings a result or preview card lists; the rest are counted. */
internal const val SHOWN_WARNINGS = 50

/** The [messages] to list, capped, and how many more there are: each may be something left out. */
internal fun shownWarnings(messages: List<String>): List<String> {
    val more = messages.size - SHOWN_WARNINGS
    val shown = messages.take(SHOWN_WARNINGS).map { it.capped() }
    return if (more > 0) shown + "And $more more, not listed here." else shown
}

internal fun ImportApplyResult.toSummary() = ImportResultSummary(
    writtenItems = writtenItems.toInt(),
    mergedItems = mergedItems.toInt(),
    skippedItems = skippedItems.toInt(),
    importedPasskeys = importedPasskeys.toInt(),
    uploadedAttachments = uploadedAttachments.toInt(),
    createdVaults = createdVaults,
    warnings = shownWarnings(warnings.map { it.message }),
)

/**
 * The characters as the `String` UniFFI takes; the characters are wiped.
 * The `String` cannot be wiped, so it lives only as long as the call.
 */
internal fun SecretInput.text(): String = use { String(it) }
