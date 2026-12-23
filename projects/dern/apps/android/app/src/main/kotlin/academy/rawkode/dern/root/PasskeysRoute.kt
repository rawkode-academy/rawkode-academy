package academy.rawkode.dern.root

import academy.rawkode.dern.PasskeyTransferTestActivity
import academy.rawkode.dern.feature.passkeys.PasskeysScreen
import academy.rawkode.dern.feature.passkeys.PasskeysService
import academy.rawkode.dern.feature.passkeys.PasskeysViewModel
import academy.rawkode.dern.ui.navigation.DernRoute
import android.content.Intent
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory

/**
 * The Passkeys route over [service]: its ViewModel lives in the route's
 * store, a child of the session's, so a lock or popping the route clears it.
 * Without a service (tests) it shows the placeholder.
 */
@Composable
internal fun PasskeysRoute(service: PasskeysService?) {
    if (service == null) {
        PlaceholderRouteScreen(DernRoute.Passkeys)
        return
    }
    val viewModel: PasskeysViewModel = viewModel(factory = viewModelFactory { initializer { PasskeysViewModel(service) } })
    val context = LocalContext.current
    PasskeysScreen(
        viewModel,
        onTransferTest = { context.startActivity(Intent(context, PasskeyTransferTestActivity::class.java)) },
    )
}
