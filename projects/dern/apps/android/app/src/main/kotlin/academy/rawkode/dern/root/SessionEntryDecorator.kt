package academy.rawkode.dern.root

import academy.rawkode.dern.ui.navigation.DernRoute
import androidx.activity.compose.LocalActivity
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.lifecycle.viewmodel.compose.LocalViewModelStoreOwner
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import androidx.navigation3.runtime.NavEntryDecorator

/**
 * Gives every entry of the unlocked back stack its own ViewModel store, a
 * child of [session]'s store: clearing the session clears every route's
 * ViewModels, and popping a route clears its own.
 *
 * Unlike `lifecycle-viewmodel-navigation3`'s decorator, the entries get no
 * saved-state registry: a route's ViewModels cannot use `SavedStateHandle`,
 * so nothing they hold reaches instance state.
 */
@Composable
internal fun rememberSessionEntryDecorator(session: SessionHolder): NavEntryDecorator<DernRoute> {
    val activity = LocalActivity.current
    val changingConfigurations = rememberUpdatedState { activity?.isChangingConfigurations == true }
    return remember(session) {
        val stores = session.entryStores()
        NavEntryDecorator(
            onPop = { contentKey ->
                // A recreated activity rebuilds the same back stack: keep
                // its ViewModels, as the session's own store is kept.
                if (!changingConfigurations.value()) stores.clear(contentKey)
            },
            decorate = { entry ->
                val owner = remember(entry.contentKey) { stores.owner(entry.contentKey) }
                CompositionLocalProvider(LocalViewModelStoreOwner provides owner) {
                    entry.Content()
                }
            },
        )
    }
}

/** The per-route stores, held in the session's own store so they are cleared with it. */
internal class EntryStores : ViewModel() {
    private val stores = mutableMapOf<Any, ViewModelStore>()

    /** The owner of [contentKey]'s ViewModels. */
    fun owner(contentKey: Any): ViewModelStoreOwner {
        val store = stores.getOrPut(contentKey) { ViewModelStore() }
        return object : ViewModelStoreOwner {
            override val viewModelStore: ViewModelStore = store
        }
    }

    /** Clears [contentKey]'s ViewModels, after its route was popped. */
    fun clear(contentKey: Any) {
        stores.remove(contentKey)?.clear()
    }

    /** The number of routes with a store, for tests. */
    val size: Int
        get() = stores.size

    override fun onCleared() {
        stores.values.forEach(ViewModelStore::clear)
        stores.clear()
    }
}

/** The session's [EntryStores]. */
internal fun SessionHolder.entryStores(): EntryStores =
    ViewModelProvider.create(
        store = viewModelStore,
        factory = viewModelFactory { initializer { EntryStores() } },
    )[EntryStores::class]
