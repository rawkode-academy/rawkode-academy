package academy.rawkode.dern.adapters

import academy.rawkode.dern.DernClipboard
import academy.rawkode.dern.OAuthKeepAliveService
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.data.SignInState
import academy.rawkode.dern.root.PendingSignIn
import academy.rawkode.dern.root.RootSource
import academy.rawkode.dern.root.SessionUpkeep
import android.content.Context
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.launch

/**
 * [RootSource] over the repository. The status is read only after the
 * lifecycle and lock events reported so far reached Rust
 * ([sessionEventsApplied]): opening the app after a sheet unlock reports
 * the foreground, which locks under the default policy, and the root must
 * never show the unlocked graph in between. An unlocked status runs
 * [unlockedUpkeep] first, when one is given; its failure never keeps the
 * root from opening.
 */
class RepositoryRootSource(
    private val repository: DernRepository,
    private val sessionEventsApplied: suspend () -> Unit,
    private val unlockedUpkeep: suspend () -> Unit = {},
) : RootSource {
    override suspend fun status(): DeviceStatus {
        sessionEventsApplied()
        val status = repository.status()
        if (status == DeviceStatus.UNLOCKED) {
            try {
                unlockedUpkeep()
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                // Retried on the next unlocked status.
            }
        }
        return status
    }

    override suspend fun activeAccountDid(): String = repository.account().did

    override suspend fun switchAccount(did: String): String = repository.switchAccount(did).did

    override val sessionExpiries: Flow<Long> = repository.sessionExpiries

    override suspend fun reauthorize() {
        repository.reauthorize()
    }
}

/** [PendingSignIn] over the repository and the Custom Tabs launcher. */
class RepositoryPendingSignIn(
    private val repository: DernRepository,
    private val launcher: CustomTabsSignInLauncher,
    override val state: SignInState,
) : PendingSignIn {
    override fun reopen() = launcher.reopen()

    override suspend fun cancel() = repository.cancelPendingOauth()

    override suspend fun submitCallback(callbackUrl: String) {
        repository.submitOauthCallback(callbackUrl)
    }
}

/**
 * [SessionUpkeep] over the repository and the platform: Rust's lazy
 * deadline check and clipboard expiry (which also refreshes the clipboard
 * countdown), the sink's own overdue check, and the sign-in keep-alive
 * service.
 */
class PlatformSessionUpkeep(
    private val context: Context,
    private val repository: DernRepository,
    private val clipboard: SensitiveClipboard,
    private val scope: CoroutineScope,
) : SessionUpkeep {
    override fun onForeground() {
        // An overdue clip the sink wrote asks Rust to expire it; a clip
        // the Flutter build's DernClipboard.copy left behind clears here.
        DernClipboard.clearIfExpired(context)
        scope.launch {
            ignoringFailures { repository.sessionState() }
            ignoringFailures { clipboard.refresh() }
        }
    }

    override fun onMainActivityDestroyed() {
        OAuthKeepAliveService.forceStop(context)
    }

    private suspend fun ignoringFailures(block: suspend () -> Unit) {
        try {
            block()
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            // Locked or failing: there is no deadline to check or clip to expire.
        }
    }
}
