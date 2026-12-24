package academy.rawkode.dern

import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.clipboard.SensitiveClipboardBanner
import academy.rawkode.dern.feature.lock.LockRoute
import academy.rawkode.dern.onboarding.OnboardingGraph
import academy.rawkode.dern.onboarding.OnboardingViewModel
import academy.rawkode.dern.purge.PdsPurgeSheet
import academy.rawkode.dern.purge.PurgeMode
import academy.rawkode.dern.purge.PurgeService
import academy.rawkode.dern.purge.PurgeSummaryHolder
import academy.rawkode.dern.purge.PurgeSummaryOverlay
import academy.rawkode.dern.purge.rememberPdsPurgeViewModel
import academy.rawkode.dern.root.DernRoot
import academy.rawkode.dern.root.FeatureRouteScreen
import academy.rawkode.dern.root.OnboardingDependencies
import academy.rawkode.dern.root.RootDependencies
import academy.rawkode.dern.root.RootViewModel
import academy.rawkode.dern.signin.PendingSignInCard
import academy.rawkode.dern.root.ShellPendingSignInCard
import academy.rawkode.dern.root.lockNotice
import academy.rawkode.dern.ui.secure.SessionActivity
import academy.rawkode.dern.ui.theme.DernAppearance
import academy.rawkode.dern.ui.secure.hardenView
import academy.rawkode.dern.ui.secure.hardenWindow
import android.os.Build
import android.os.Bundle
import android.view.MotionEvent
import android.view.ViewGroup
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.launch

/**
 * The app's one activity. Its class name is fixed: the autofill and
 * credential provider settings, the auto-lock and the notifications point
 * at it.
 *
 * It hardens its window (`FLAG_SECURE` unless the user allowed screenshots
 * until the next lock, no recents snapshot, other apps' overlays hidden,
 * obscured touches dropped, no autofill of itself, accessibility tools
 * only), hosts the Compose root and the privacy shield, and reports
 * activity, starts and stops to the session. A `FragmentActivity`, because
 * BiometricPrompt needs one.
 */
class MainActivity : FragmentActivity() {
    private lateinit var dependencies: RootDependencies

    private val rootViewModel: RootViewModel by viewModels { RootViewModel.factory(dependencies) }

    // Activity-scoped like the root, so a set-up in flight survives the
    // root moving on; it holds no secret beyond a pairing ticket, which it
    // drops when the pairing ends or Dern locks. Created only when the
    // dependencies wire onboarding.
    private val onboardingViewModel: OnboardingViewModel by viewModels {
        OnboardingViewModel.factory(checkNotNull(dependencies.onboarding).service)
    }

    // Activity-scoped, outside the session store: the PDS purge runs here
    // and its summary (counts only) outlives the reset the purge causes.
    private val purgeSummaryHolder: PurgeSummaryHolder by viewModels()

    /** Resumed: false shields the window. */
    private var isResumedForShield by mutableStateOf(false)

    /** The focused window in multi-window: false shields the window. */
    private var isTopResumed by mutableStateOf(true)

    private val uiSessionActivity = SessionActivity { dependencies.sessionActivity.recordActivity() }

    override fun onCreate(savedInstanceState: Bundle?) {
        dependencies = RootDependencies.from(this)
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        hardenWindow(window, captureAllowed = false)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            setRecentsScreenshotEnabled(false)
        }
        dependencies.activityHost.attach(this)

        val lock = dependencies.lockController
        val clipboard = dependencies.sensitiveClipboard
        val totpCode = dependencies.totpCode
        val storedAppearance = dependencies.appearance
        val onboarding = dependencies.onboarding
        val unlock = dependencies.unlockSource
        val settings = dependencies.settings
        val pendingSignIn = dependencies.pendingSignIn
        val purge = dependencies.purge
        val shellSync = dependencies.shellSync
        val passkeyTransfers = dependencies.passkeyTransfers
        setContent {
            // Collected whatever the lifecycle: the first frame after a
            // return to the foreground must already show a lock that
            // happened while the activity was stopped.
            val state by rootViewModel.state.collectAsState()
            val epoch by lock.lockEpoch.collectAsState()
            val captureAllowed by lock.screenCaptureAllowed.collectAsState()
            val appearance = storedAppearance?.collectAsState()?.value ?: DernAppearance()
            DernRoot(
                state = state,
                lockEpoch = epoch,
                windowShielded = !isResumedForShield || !isTopResumed,
                captureAllowed = captureAllowed,
                sessionActivity = uiSessionActivity,
                onLock = { lock.lockNow(LockReason.EXPLICIT) },
                clipboardBanner = { if (clipboard != null) SensitiveClipboardBanner(clipboard, totpCode) },
                appearance = appearance,
                onboarding = onboarding?.let { { OnboardingRoot(it, purge) } },
                // A successful unlock reads the status again, which starts
                // a new session holder for the unlocked account.
                lockScreen = { modifier ->
                    LockRoute(
                        source = unlock,
                        onUnlocked = rootViewModel::refresh,
                        modifier = modifier,
                        notice = lockNotice(passkeyTransfers?.state?.collectAsState()?.value),
                    )
                },
                routeContent = { route, session ->
                    FeatureRouteScreen(route, session, dependencies, purgeSummaryHolder)
                },
                passkeyTransfers = passkeyTransfers,
                onSignInAgain = rootViewModel::signInAgain,
                onSwitchAccount = { did -> rootViewModel.switchAccount(did) },
                settings = settings,
                pendingSignIn = { if (pendingSignIn != null) ShellPendingSignInCard(pendingSignIn) },
                purgeSummary = {
                    PurgeSummaryOverlay(purgeSummaryHolder.summary, epoch, onDismiss = purgeSummaryHolder::dismiss)
                },
                sync = shellSync,
            )
        }
        val content = findViewById<ViewGroup>(android.R.id.content)
        hardenView(content)
        for (index in 0 until content.childCount) hardenView(content.getChildAt(index))

        // The screenshot opt-in applies only while this window is resumed;
        // onPause puts FLAG_SECURE back.
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.RESUMED) {
                lock.screenCaptureAllowed.collect { allowed -> hardenWindow(window, allowed) }
            }
        }
    }

    /**
     * The onboarding graph, with the pending sign-in card; a set-up that
     * ended makes the root read the status. With [purge], "Reset existing
     * Dern data on PDS" opens the signed-out purge sheet.
     */
    @Composable
    private fun OnboardingRoot(onboarding: OnboardingDependencies, purge: PurgeService?) {
        val signInCard: @Composable (() -> Unit, (String) -> Unit) -> Unit = { onCancel, onSubmitCallback ->
            PendingSignInCard(
                state = onboarding.signInState,
                onReopen = onboarding::reopenSignIn,
                onCancel = onCancel,
                onSubmitCallback = onSubmitCallback,
            )
        }
        OnboardingGraph(
            viewModel = onboardingViewModel,
            onSetUpEnded = rootViewModel::refresh,
            signInCard = signInCard,
            purgeSheet = purge?.let { service ->
                { onClose ->
                    PdsPurgeSheet(
                        viewModel = rememberPdsPurgeViewModel(PurgeMode.SignedOut, service, purgeSummaryHolder),
                        onClose = onClose,
                        signInCard = signInCard,
                    )
                }
            },
        )
    }

    override fun onStart() {
        super.onStart()
        dependencies.sessionUpkeep.onForeground()
        rootViewModel.refresh()
    }

    override fun onResume() {
        super.onResume()
        dependencies.sessionUpkeep.onForeground()
        isResumedForShield = true
    }

    override fun onPause() {
        isResumedForShield = false
        hardenWindow(window, captureAllowed = false)
        super.onPause()
    }

    override fun onTopResumedActivityChanged(isTopResumedActivity: Boolean) {
        super.onTopResumedActivityChanged(isTopResumedActivity)
        isTopResumed = isTopResumedActivity
    }

    override fun dispatchTouchEvent(event: MotionEvent): Boolean {
        dependencies.sessionActivity.recordActivity()
        return super.dispatchTouchEvent(event)
    }

    // Every key the activity dispatches (hardware keyboards, D-pads). Soft
    // keyboard input never arrives here: the Dern text fields report it.
    override fun onUserInteraction() {
        super.onUserInteraction()
        dependencies.sessionActivity.recordActivity()
    }

    override fun onDestroy() {
        dependencies.activityHost.detach(this)
        dependencies.sessionUpkeep.onMainActivityDestroyed()
        super.onDestroy()
    }
}
