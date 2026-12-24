package academy.rawkode.dern.root

import academy.rawkode.dern.feature.passkeys.PasskeyTransferState
import academy.rawkode.dern.feature.passkeys.PasskeyTransfers
import academy.rawkode.dern.feature.passkeys.PasskeysScreen
import academy.rawkode.dern.feature.passkeys.PasskeysService
import academy.rawkode.dern.feature.passkeys.PasskeysViewModel
import academy.rawkode.dern.feature.passkeys.ReceivedPasskeysScreen
import academy.rawkode.dern.feature.passkeys.ReceivedPasskeysViewModel
import academy.rawkode.dern.ui.navigation.DernRoute
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory

/**
 * The Passkeys route over [service]: its ViewModel lives in the route's
 * store, a child of the session's, so a lock or popping the route clears it.
 * Without a service (tests) it shows the placeholder.
 */
@Composable
internal fun PasskeysRoute(service: PasskeysService?, transfers: PasskeyTransfers?, onOpenReceived: () -> Unit) {
    if (service == null) {
        PlaceholderRouteScreen(DernRoute.Passkeys)
        return
    }
    val viewModel: PasskeysViewModel = viewModel(factory = viewModelFactory { initializer { PasskeysViewModel(service) } })
    PasskeysScreen(viewModel, transfers = transfers, onOpenReceived = onOpenReceived)
}

/** The route that sorts the passkeys another app sent into vaults; its ViewModel lives like [PasskeysRoute]'s. */
@Composable
internal fun ReceivedPasskeysRoute(service: PasskeysService?, transfers: PasskeyTransfers?, onClose: () -> Unit) {
    if (service == null || transfers == null) {
        PlaceholderRouteScreen(DernRoute.ReceivedPasskeys)
        return
    }
    val viewModel: ReceivedPasskeysViewModel =
        viewModel(factory = viewModelFactory { initializer { ReceivedPasskeysViewModel(transfers, service) } })
    ReceivedPasskeysScreen(viewModel, onClose)
}

/**
 * Takes the user to the passkeys that wait, once for each transfer in each
 * session: they arrive while another app is in front, and Dern may have
 * locked under it. A transfer that ended while Dern was locked is said here,
 * because the screen that started it is gone.
 */
@Composable
internal fun OfferReceivedPasskeys(session: SessionHolder, transfers: PasskeyTransfers) {
    val waiting = transfers.state.collectAsState().value is PasskeyTransferState.Waiting
    LaunchedEffect(session, transfers) {
        if (session.passkeysOffered != null) return@LaunchedEffect
        session.passkeysOffered = false
        val ended = transfers.state.value as? PasskeyTransferState.Ended ?: return@LaunchedEffect
        session.notice = ended.message
        transfers.acknowledge()
    }
    LaunchedEffect(session, waiting) {
        if (waiting && session.passkeysOffered != true && DernRoute.ReceivedPasskeys !in session.backStack) {
            session.open(DernRoute.ReceivedPasskeys)
        }
        session.passkeysOffered = waiting
    }
}

/** What the lock screen says about a transfer, or `null`: how many arrived, never which. */
internal fun lockNotice(state: PasskeyTransferState?): String? = when (state) {
    is PasskeyTransferState.Waiting -> {
        val passkeys = if (state.count == 1) "1 passkey arrived." else "${state.count} passkeys arrived."
        "$passkeys Unlock Dern to choose a vault for each. It forgets them 10 minutes after it locked."
    }
    is PasskeyTransferState.Ended -> state.message
    PasskeyTransferState.Idle, PasskeyTransferState.Receiving, null -> null
}
