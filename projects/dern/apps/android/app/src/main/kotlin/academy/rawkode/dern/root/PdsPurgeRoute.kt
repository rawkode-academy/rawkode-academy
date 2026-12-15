package academy.rawkode.dern.root

import academy.rawkode.dern.purge.PdsPurgeScreen
import academy.rawkode.dern.purge.PdsPurgeViewModel
import academy.rawkode.dern.purge.PurgeMode
import academy.rawkode.dern.purge.PurgeRunner
import academy.rawkode.dern.purge.PurgeService
import androidx.compose.runtime.Composable
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory

/**
 * The Danger Zone's PDS purge: its ViewModel lives in the route's store, a
 * child of the session's, so a lock or leaving the page clears it. The
 * purge itself runs in [runner], the activity's summary holder, because
 * it ends the session while it runs.
 */
@Composable
internal fun PdsPurgeRoute(service: PurgeService, runner: PurgeRunner, onClose: () -> Unit) {
    val viewModel: PdsPurgeViewModel = viewModel(
        factory = viewModelFactory { initializer { PdsPurgeViewModel(PurgeMode.SignedIn, service, runner) } },
    )
    PdsPurgeScreen(viewModel, onClose = onClose)
}
