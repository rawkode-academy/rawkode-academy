package academy.rawkode.sough

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.isActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

internal data class ReaderState(
    val filter: Filter = Filter(),
    val library: Library = Library(),
    val story: Story? = null,
    val text: String? = null,
    val loading: Boolean = false,
    val saving: Boolean = false,
    val error: String? = null,
)

internal class ReaderModel(
    private val reader: Reader,
    private val io: CoroutineDispatcher = Dispatchers.IO,
) : ViewModel() {
    private val current = MutableStateFlow(ReaderState())
    val state = current.asStateFlow()
    private var request: Job? = null

    fun refresh(filter: Filter = current.value.filter) {
        val previous = current.value
        val samePage = previous.filter.copy(limit = filter.limit) == filter
        if (!samePage) current.value = ReaderState(filter = filter, saving = previous.saving)
        read {
            val library = withContext(io) { reader.load(filter) }
            current.update { it.copy(filter = filter, library = library) }
            val story = current.value.story
            if (story != null && current.value.text == null) loadBody(story)
        }
    }

    fun open(story: Story) {
        current.update { it.copy(story = story, text = null) }
        read { loadBody(story) }
    }

    private suspend fun loadBody(story: Story) {
        val text = withContext(io) { reader.body(story.id) }
        current.update { it.copy(text = text) }
    }

    fun back() {
        if (current.value.story != null) {
            current.update { it.copy(story = null, text = null) }
            refresh()
        } else {
            refresh(Filter(Shelf.Library))
        }
    }

    private fun read(block: suspend () -> Unit) {
        request?.cancel()
        request = viewModelScope.launch {
            current.update { it.copy(loading = true, error = null) }
            try {
                block()
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                current.update { it.copy(error = "Could not read the local library.") }
            } finally {
                if (isActive) current.update { it.copy(loading = false) }
            }
        }
    }

    fun enqueue(id: String) = write { reader.enqueue(id) }
    fun subscribe(url: String) = write { reader.subscribe(url.trim()) }

    private fun write(block: suspend () -> Unit) {
        if (current.value.saving) return
        viewModelScope.launch {
            current.update { it.copy(saving = true) }
            try {
                withContext(io) { block() }
                refresh()
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                current.update { it.copy(error = "Could not save that change.") }
            } finally {
                current.update { it.copy(saving = false) }
            }
        }
    }
}
