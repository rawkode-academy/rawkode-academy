package academy.rawkode.dern.root

import academy.rawkode.dern.feature.passkeys.PasskeyTransfers
import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.settings.SettingsDependencies
import academy.rawkode.dern.ui.secure.LocalSessionActivity
import academy.rawkode.dern.ui.secure.LocalWindowProtection
import academy.rawkode.dern.ui.secure.SessionActivity
import academy.rawkode.dern.ui.secure.ShieldedContent
import academy.rawkode.dern.ui.secure.WindowProtection
import academy.rawkode.dern.ui.theme.DernAppearance
import academy.rawkode.dern.ui.theme.DernTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.LocalSaveableStateRegistry
import androidx.compose.runtime.saveable.SaveableStateRegistry
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.viewmodel.compose.LocalViewModelStoreOwner

/** Test tags of the root graphs. */
object RootTags {
    const val ONBOARDING = "root-onboarding"
    const val LOCK_SCREEN = "root-lock-screen"
    const val UNLOCKED = "root-unlocked"
}

/**
 * The whole main window: the theme, the window protection every Dern
 * dialog reads, and the graph [state] picks, behind the privacy shield.
 *
 * The shield covers the window while [windowShielded] (the activity is not
 * resumed, or not the focused window in multi-window), while the root waits
 * for its first status, and between a lock and the first frame of the
 * locked root ([RootUiState.epoch] behind [lockEpoch]).
 *
 * [onboarding] is the graph a device that is not set up shows; `null`
 * shows a placeholder. [lockScreen] draws the locked root, with the modifier it is given.
 * [purgeSummary] draws the last PDS purge's summary above whichever graph
 * follows the reset, outside the session (§6.6). [sync] backs the app
 * bar's "Sync N" and Refresh on every tab; `null` leaves them out.
 */
@Composable
fun DernRoot(
    state: RootUiState,
    lockEpoch: Long,
    windowShielded: Boolean,
    captureAllowed: Boolean,
    sessionActivity: SessionActivity,
    onLock: () -> Unit,
    clipboardBanner: @Composable () -> Unit = {},
    appearance: DernAppearance = DernAppearance(),
    onboarding: (@Composable () -> Unit)? = null,
    lockScreen: @Composable (Modifier) -> Unit = { Box(it.fillMaxSize()) },
    routeContent: RouteContent = { route, _ -> PlaceholderRouteScreen(route) },
    onSignInAgain: (() -> Unit)? = null,
    onSwitchAccount: (String) -> Unit = {},
    settings: SettingsDependencies? = null,
    pendingSignIn: @Composable () -> Unit = {},
    purgeSummary: @Composable () -> Unit = {},
    sync: ShellSyncSource? = null,
    passkeyTransfers: PasskeyTransfers? = null,
) {
    val shielded = windowShielded || state.epoch != lockEpoch || state.root is Root.Loading
    DernTheme(appearance) {
        WithoutInstanceState {
            CompositionLocalProvider(
                LocalWindowProtection provides WindowProtection(
                    captureAllowed = captureAllowed,
                    shieldVisible = shielded,
                    lockEpoch = lockEpoch,
                ),
                LocalSessionActivity provides sessionActivity,
            ) {
                ShieldedContent(shielded = shielded, modifier = Modifier.fillMaxSize()) {
                    when (val root = state.root) {
                        Root.Loading -> Box(Modifier.fillMaxSize())
                        Root.NotSetUp -> Box(Modifier.fillMaxSize().testTag(RootTags.ONBOARDING)) {
                            if (onboarding == null) OnboardingPlaceholder() else onboarding()
                        }
                        Root.Locked -> lockScreen(Modifier.testTag(RootTags.LOCK_SCREEN))
                        is Root.Unlocked -> SessionScope(root.session) {
                            if (passkeyTransfers != null) OfferReceivedPasskeys(root.session, passkeyTransfers)
                            val actions = ShellActions(onLock, onSignInAgain, onSwitchAccount)
                            UnlockedShell(
                                session = root.session,
                                onLock = onLock,
                                onSignInAgain = onSignInAgain,
                                banner = clipboardBanner,
                                pendingSignIn = pendingSignIn,
                                routeContent = { route, session ->
                                    SessionRouteScreen(route, session, settings, actions, routeContent)
                                },
                                sync = sync,
                            )
                        }
                    }
                    purgeSummary()
                }
            }
        }
    }
}

/**
 * Keeps [content]'s `rememberSaveable` state in memory only: it survives
 * recomposition but is never written to the activity's instance state, so
 * no screen can leak a value to a saved `Bundle` by accident.
 */
@Composable
internal fun WithoutInstanceState(content: @Composable () -> Unit) {
    val registry = remember { SaveableStateRegistry(restoredValues = null) { true } }
    CompositionLocalProvider(LocalSaveableStateRegistry provides registry, content = content)
}

/**
 * Makes [session] the ViewModel store owner of [content], so every
 * ViewModel created inside is cleared when the session ends. Draws nothing
 * once the session has ended.
 */
@Composable
private fun SessionScope(session: SessionHolder, content: @Composable () -> Unit) {
    if (!session.isActive || session.backStack.isEmpty()) return
    CompositionLocalProvider(LocalViewModelStoreOwner provides session, content = content)
}

/** What the root shows for a device that is not set up when no onboarding graph is wired, as in the root's tests. */
@Composable
private fun OnboardingPlaceholder() {
    RootPlaceholder(title = "Welcome to Dern", body = "Set up this device to get started.")
}

/** A screen still to be built: its title and a line of text. */
@Composable
internal fun RootPlaceholder(title: String, body: String, modifier: Modifier = Modifier) {
    Surface(modifier = modifier.fillMaxSize()) {
        Column(
            modifier = Modifier
                .safeDrawingPadding()
                .padding(24.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterVertically),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text(text = title, style = MaterialTheme.typography.headlineSmall, textAlign = TextAlign.Center)
            Text(text = body, style = MaterialTheme.typography.bodyMedium, textAlign = TextAlign.Center)
        }
    }
}
