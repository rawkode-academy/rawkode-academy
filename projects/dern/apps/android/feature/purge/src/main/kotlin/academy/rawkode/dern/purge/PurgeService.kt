package academy.rawkode.dern.purge

import academy.rawkode.dern.core.PdsPurgeSummary
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.ProtectionProvider
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.data.ReauthenticationScope
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.flow.StateFlow

/**
 * What the PDS purge sheet needs from the Rust core. A narrow view of
 * [DernRepository] and the protection helpers, so the sheet's tests can
 * drive it; [RepositoryPurgeService] is the real one.
 *
 * Rust is the authority for every gate: it checks the typed DID against
 * the account it purges, redeems the `Purge` re-authentication ticket, and
 * owns the sign-in. The repository deletes the Keystore device key and
 * resets the app after a purge that wiped this device.
 */
interface PurgeService {
    /** Increments on every lock and account reset. */
    val lockEpoch: StateFlow<Long>

    /** How the signed-in purge re-authenticates: a passphrase field, or only the system prompt. */
    suspend fun reauthenticationMethod(): ReauthenticationMethod

    /** What a purge of the signed-in account would delete. */
    suspend fun preview(): PdsPurgeSummary

    /** What a purge of the account behind [handle] would delete, signing in first. */
    suspend fun previewWithSignIn(handle: String): PdsPurgeSummary

    /**
     * Deletes the signed-in account's Dern data from its PDS and resets this
     * device, after a fresh re-authentication with [passphrase] (or the
     * device prompt when it is `null`) and the typed [confirmDid].
     * [passphrase] is wiped whatever happens.
     */
    suspend fun purge(confirmDid: String, passphrase: SecretInput?): PdsPurgeSummary

    /** Deletes the Dern data of the account behind [handle], signing in first, and resets this device. */
    suspend fun purgeWithSignIn(handle: String, confirmDid: String): PdsPurgeSummary

    /**
     * Cancels the sign-in waiting in the browser, if any, before it
     * returns: a sign-in started afterwards is never the one it cancels.
     */
    fun cancelPendingSignIn()

    /** Hands Rust the address the browser ended on; Rust checks its state and port. */
    suspend fun submitSignInCallback(callbackUrl: String)
}

/** [PurgeService] over the repository and the protection helpers. */
class RepositoryPurgeService(
    private val repository: DernRepository,
    private val protection: ProtectionProvider,
    lock: LockController,
) : PurgeService {
    override val lockEpoch: StateFlow<Long> = lock.lockEpoch

    override suspend fun reauthenticationMethod(): ReauthenticationMethod = protection.reauthenticationMethod()

    override suspend fun preview(): PdsPurgeSummary = repository.previewPurgePds()

    override suspend fun previewWithSignIn(handle: String): PdsPurgeSummary =
        repository.previewPurgePdsWithSignIn(handle.trim())

    override suspend fun purge(confirmDid: String, passphrase: SecretInput?): PdsPurgeSummary =
        protection.withReauthentication(ReauthenticationScope.Purge, passphrase) { ticket ->
            // wipeLocal: the purged account's keyring and database go too,
            // as in the Flutter build; the repository then deletes the
            // Keystore key and resets the app.
            repository.purgePdsAndReset(confirmDid, ticket, wipeLocal = true)
        }

    override suspend fun purgeWithSignIn(handle: String, confirmDid: String): PdsPurgeSummary =
        repository.purgePdsWithSignIn(handle.trim(), confirmDid)

    override fun cancelPendingSignIn() {
        repository.cancelPendingOauthNow()
    }

    override suspend fun submitSignInCallback(callbackUrl: String) {
        repository.submitOauthCallback(callbackUrl)
    }
}
