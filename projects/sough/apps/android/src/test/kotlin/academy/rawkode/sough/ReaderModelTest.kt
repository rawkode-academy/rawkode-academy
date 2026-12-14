package academy.rawkode.sough

import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewmodel.viewModelFactory
import kotlinx.coroutines.*
import kotlinx.coroutines.test.*
import org.junit.After
import org.junit.Assert.*
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class ReaderModelTest {
    private val main = StandardTestDispatcher()
    private val store = ViewModelStore()
    private val story = Story("id", "Episode", "Show", true)
    private val reader = object : Reader {
        var offline = false
        var queue = emptyList<Story>()
        var started = false
        var cancelled = false
        override suspend fun load(filter: Filter): Library {
            check(!offline)
            return Library(stories = listOf(story), queue = queue)
        }
        override suspend fun body(id: String): String {
            started = true
            try {
                if (id == "slow") awaitCancellation()
                return "Cached body"
            } finally {
                cancelled = !currentCoroutineContext().isActive
            }
        }
        override suspend fun enqueue(id: String) { queue = listOf(story) }
        override suspend fun subscribe(url: String) = error("Unexpected network request")
    }
    private val model by lazy {
        ViewModelProvider.create(store, viewModelFactory {
            addInitializer(ReaderModel::class) { ReaderModel(reader, main) }
        })[ReaderModel::class]
    }

    @Before fun setUp() = Dispatchers.setMain(main)
    @After fun tearDown() {
        store.clear()
        Dispatchers.resetMain()
    }

    @Test fun failedReloadKeepsTheLastGoodPageAndBody() = runTest(main) {
        model.refresh()
        advanceUntilIdle()
        model.open(story)
        advanceUntilIdle()
        reader.offline = true
        model.refresh()
        advanceUntilIdle()
        assertEquals(listOf(story), model.state.value.library.stories)
        assertEquals("Cached body", model.state.value.text)
        assertNotNull(model.state.value.error)
    }

    @Test fun closingDetailDiscardsLateResultAndReloadsQueue() = runTest(main) {
        model.open(story.copy(id = "slow"))
        runCurrent()
        assertTrue(reader.started)
        model.back()
        model.enqueue(story.id)
        advanceUntilIdle()
        assertTrue(reader.cancelled)
        assertNull(model.state.value.story)
        assertNull(model.state.value.error)
        assertEquals(listOf(story), model.state.value.library.queue)
    }

    @Test fun clearingOwnerCancelsAnOutstandingRead() = runTest(main) {
        model.open(story.copy(id = "slow"))
        runCurrent()
        store.clear()
        advanceUntilIdle()
        assertTrue(reader.cancelled)
        assertNull(model.state.value.error)
    }
}
