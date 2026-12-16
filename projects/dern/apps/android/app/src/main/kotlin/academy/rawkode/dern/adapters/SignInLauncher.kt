package academy.rawkode.dern.adapters

import academy.rawkode.dern.LockStage
import academy.rawkode.dern.OAuthKeepAliveService
import academy.rawkode.dern.data.ClientHandle
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.SignInLauncher
import academy.rawkode.dern.data.SignInState
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Handler
import android.os.Looper
import androidx.browser.customtabs.CustomTabsClient
import androidx.browser.customtabs.CustomTabsIntent
import androidx.core.net.toUri
import java.net.URI
import java.net.URISyntaxException
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference

/** Keeps the process from being frozen while the user signs in in the browser. */
interface SignInKeepAlive {
    /** The browser is about to take the foreground. */
    fun start()

    /** The sign-in ended. */
    fun stop()
}

/** [SignInKeepAlive] over the `shortService` that keeps Rust's loopback listener running. */
class ServiceSignInKeepAlive(private val context: Context) : SignInKeepAlive {
    override fun start() = OAuthKeepAliveService.start(context)

    override fun stop() = OAuthKeepAliveService.stop(context)
}

/**
 * [SignInLauncher] over Custom Tabs, salvaged from the Flutter bridge's
 * `openSignInUrl`:
 * - it refuses any page that is not `https` with a host: the pending
 *   sign-in is cancelled and the operation fails with that refusal;
 * - it starts the keep-alive service and publishes the page to [state];
 * - it opens a Custom Tab with sharing turned off, from the attached
 *   activity or else as a new task, and falls back to any browser when
 *   no Custom Tabs browser is installed; a tab over the attached activity
 *   is announced to [ActivityHost.foreignActivities] first.
 *
 * Every lock ends the sign-in here too, as a [LockStage.SignIn] hook:
 * Rust's lock fan-out has already cancelled it, and the card and
 * keep-alive must not outlive it.
 */
class CustomTabsSignInLauncher(
    private val application: Context,
    private val host: ActivityHost,
    private val handle: ClientHandle,
    val state: SignInState,
    private val lock: LockController,
    private val keepAlive: SignInKeepAlive = ServiceSignInKeepAlive(application),
    private val customTabsPackage: (Context) -> String? = ::defaultCustomTabsPackage,
    private val mainThread: Handler = Handler(Looper.getMainLooper()),
) : SignInLauncher {
    private val refusal = AtomicReference<DernFailure?>(null)
    private val launchGeneration = AtomicLong(0)

    init {
        lock.registerLockHook(LockStage.SignIn, "sign-in state") { signInEnded() }
    }

    override fun open(url: String) {
        val uri = signInUri(url)
        if (uri == null) {
            refuse()
            return
        }
        keepAlive.start()
        state.publish(url)
        val generation = launchGeneration.incrementAndGet()
        val lockEpoch = lock.lockEpoch.value
        mainThread.post { launch(uri, generation, lockEpoch) }
    }

    /** Opens the pending sign-in page again, for the pending sign-in card. */
    fun reopen() {
        val uri = state.pendingSignInUrl.value?.let(::signInUri) ?: return
        val generation = launchGeneration.incrementAndGet()
        val lockEpoch = lock.lockEpoch.value
        mainThread.post { launch(uri, generation, lockEpoch) }
    }

    override fun signInEnded() {
        launchGeneration.incrementAndGet()
        keepAlive.stop()
        state.clear()
    }

    override fun takeRefusal(): DernFailure? = refusal.getAndSet(null)

    private fun refuse() {
        launchGeneration.incrementAndGet()
        refusal.set(DernFailure.Failed(REFUSED_TEXT))
        state.clear()
        // Registered before Rust asked for the page, so this ends its wait now.
        runCatching { handle.client().cancelPendingOauth() }
    }

    private fun launch(uri: Uri, generation: Long, lockEpoch: Long) {
        if (launchGeneration.get() != generation ||
            state.pendingSignInUrl.value == null ||
            lock.lockEpoch.value != lockEpoch
        ) {
            return
        }
        val activity = host.current()
        val context: Context = activity ?: application
        val newTask = activity == null
        // The tab covers the main activity: its stop is not a trip to the
        // background, or Rust would lock and cancel this very sign-in.
        if (activity != null) host.foreignActivities?.expectForeignActivity()
        val browser = customTabsPackage(context)
        val opened = browser != null && startIfPossible(context, signInCustomTabIntent(uri, browser, newTask))
        if (!opened && !startIfPossible(context, signInBrowserIntent(uri, newTask))) {
            host.foreignActivities?.stopExpectingForeignActivity()
        }
    }

    private fun startIfPossible(context: Context, intent: Intent): Boolean = try {
        context.startActivity(intent)
        true
    } catch (_: ActivityNotFoundException) {
        false
    } catch (_: SecurityException) {
        false
    }

    companion object {
        internal const val REFUSED_TEXT = "Dern only opens sign-in pages over https. The sign-in was cancelled."
    }
}

private fun defaultCustomTabsPackage(context: Context): String? =
    runCatching { CustomTabsClient.getPackageName(context, null) }.getOrNull()?.takeIf { it.isNotBlank() }

/**
 * [url] as a sign-in page Dern may open: it must parse strictly, use
 * `https` and name a host. `null` for anything else.
 */
internal fun signInUri(url: String): Uri? {
    val parsed = try {
        URI(url)
    } catch (_: URISyntaxException) {
        return null
    }
    if (!parsed.scheme.equals("https", ignoreCase = true)) return null
    if (parsed.host.isNullOrEmpty()) return null
    return url.toUri()
}

/** The Custom Tab for a sign-in page: the page title shown, sharing off (the URL is the user's sign-in). */
internal fun signInCustomTabIntent(uri: Uri, browserPackage: String, newTask: Boolean): Intent {
    val customTab = CustomTabsIntent.Builder()
        .setShowTitle(true)
        .setShareState(CustomTabsIntent.SHARE_STATE_OFF)
        .build()
    return customTab.intent.apply {
        data = uri
        setPackage(browserPackage)
        if (newTask) addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    }
}

/** Any browser, when no Custom Tabs browser is installed. */
internal fun signInBrowserIntent(uri: Uri, newTask: Boolean): Intent =
    Intent(Intent.ACTION_VIEW, uri).apply {
        addCategory(Intent.CATEGORY_BROWSABLE)
        if (newTask) addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    }
