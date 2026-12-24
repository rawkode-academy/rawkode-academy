package academy.rawkode.dern.adapters

import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.feature.passkeys.PasskeyTransferSource
import android.app.Activity
import androidx.credentials.providerevents.ProviderEventsManager
import androidx.credentials.providerevents.exception.ImportCredentialsCancellationException
import androidx.credentials.providerevents.exception.ImportCredentialsInvalidJsonException
import androidx.credentials.providerevents.exception.ImportCredentialsNoExportOptionException
import androidx.credentials.providerevents.exception.ImportCredentialsProviderConfigurationException
import androidx.credentials.providerevents.exception.ImportCredentialsUnknownCallerException
import androidx.credentials.providerevents.transfer.CredentialTypes
import androidx.credentials.providerevents.transfer.ImportCredentialsRequest
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext

/**
 * [PasskeyTransferSource] over Android's credential transfer: the system asks
 * which app to take passkeys from, and that app sends them.
 *
 * AndroidX hands the document over in a file under [cacheDir]. It deletes the
 * file itself; [deleteLeftovers] makes sure, before and after each transfer
 * and when the app starts, in case Dern was killed in between. The document
 * also passes through a `String` of the library's, which can't be wiped.
 *
 * No failure quotes the library: its message could quote what arrived.
 */
class SystemPasskeyTransferSource internal constructor(
    private val cacheDir: File,
    private val host: ActivityHost,
    private val transfer: suspend (Activity) -> String,
) : PasskeyTransferSource {
    constructor(cacheDir: File, host: ActivityHost) : this(cacheDir, host, ::importPasskeys)

    override suspend fun receive(): ByteArray? {
        deleteLeftovers()
        try {
            return withContext(Dispatchers.Main.immediate) {
                val activity = host.require()
                host.foreignActivities?.expectForeignActivity()
                try {
                    transfer(activity)
                } finally {
                    host.foreignActivities?.stopExpectingForeignActivity()
                }
            }.encodeToByteArray()
        } catch (e: CancellationException) {
            throw e
        } catch (e: DernFailure) {
            throw e
        } catch (_: ImportCredentialsCancellationException) {
            return null
        } catch (e: Exception) {
            throw DernFailure.Failed(reason(e))
        } finally {
            withContext(NonCancellable) { deleteLeftovers() }
        }
    }

    /** Deletes what a transfer left behind. */
    suspend fun deleteLeftovers() {
        withContext(Dispatchers.IO) { File(cacheDir, TRANSFER_DIRECTORY).deleteRecursively() }
    }

    companion object {
        /** The directory AndroidX writes a transfer to. */
        internal const val TRANSFER_DIRECTORY = "import_export_temp"

        internal const val NO_APP_TEXT = "No app offered passkeys, or the other app refused to send them."
        internal const val REFUSED_TEXT = "The other app doesn't send passkeys to Dern."
        internal const val INVALID_TEXT = "Dern could not read what the other app sent. Nothing was saved."
        internal const val UNSUPPORTED_TEXT =
            "This phone can't move passkeys between apps yet. Update Google Play services and try again."
        internal const val FAILED_TEXT = "Android could not finish the transfer. Nothing was saved."

        /** By type, because R8 renames the classes. */
        private fun reason(e: Exception): String = when (e) {
            is ImportCredentialsNoExportOptionException -> NO_APP_TEXT
            is ImportCredentialsUnknownCallerException -> REFUSED_TEXT
            is ImportCredentialsInvalidJsonException -> INVALID_TEXT
            is ImportCredentialsProviderConfigurationException -> UNSUPPORTED_TEXT
            else -> FAILED_TEXT
        }
    }
}

private suspend fun importPasskeys(activity: Activity): String =
    ProviderEventsManager.create(activity).importCredentials(
        activity,
        ImportCredentialsRequest(setOf(CredentialTypes.CREDENTIAL_TYPE_PUBLIC_KEY), emptySet()),
    ).response.responseJson
