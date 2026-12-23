package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.ui.navigation.ItemShelf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

/** What was put away: the archive, Trash restore, and permanent deletion only after a confirmation. */
@OptIn(ExperimentalCoroutinesApi::class)
class VaultItemsViewModelTest {
    private val personal = vault("personal", items = 3u)

    @Before
    fun setUp() {
        Dispatchers.setMain(UnconfinedTestDispatcher())
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun fakes() = FakeVaults(FakeVaultsSource(cached = listOf(personal, vault("shared", role = "reader")))).also {
        it.source.archived[personal.reference] = listOf(
            itemSummary("Zulu", archived = true),
            itemSummary("alpha", archived = true),
        )
        it.source.trashed[personal.reference] = listOf(itemSummary("Gone", trashed = true))
    }

    private fun FakeVaults.model(shelf: ItemShelf, vault: String? = personal.reference) =
        VaultItemsViewModel(dependencies, vault, shelf).also { it.reload() }

    @Test
    fun eachShelfListsItsItemsByName() {
        val archive = fakes().model(ItemShelf.Archived)
        assertEquals("personal", archive.state.value.vaultName)
        assertEquals(listOf("alpha", "Zulu"), archive.state.value.rows.map { it.name })

        val trash = fakes().model(ItemShelf.Trash)
        assertEquals(listOf("Gone"), trash.state.value.rows.map { it.name })
        assertTrue(trash.state.value.rows.single().trashed)
    }

    @Test
    fun withoutAVaultAShelfSpansThemAll() {
        val fakes = fakes()
        val model = fakes.model(ItemShelf.Trash, vault = null)

        assertEquals(listOf("Gone"), model.state.value.rows.map { it.name })
        assertEquals("name of ${personal.reference}", model.state.value.rows.single().vaultName)
        assertEquals(1, fakes.source.count("allTrashedItems"))
    }

    @Test
    fun purgingNeedsAConfirmation() {
        val fakes = fakes()
        val model = fakes.model(ItemShelf.Trash)
        val row = model.state.value.rows.single()

        model.requestPurge(row)

        assertEquals(row, model.state.value.purgeCandidate)
        assertEquals("asking deletes nothing", 0, fakes.source.count("purgeTrashedItem"))

        model.dismissPurge()
        assertNull(model.state.value.purgeCandidate)
        model.confirmPurge()
        assertEquals("a dismissed confirmation deletes nothing", 0, fakes.source.count("purgeTrashedItem"))

        model.requestPurge(row)
        model.confirmPurge()

        assertEquals(listOf(row.itemId), fakes.source.purged)
        assertNull(model.state.value.purgeCandidate)
        assertTrue(model.state.value.rows.isEmpty())
    }

    @Test
    fun onlyTrashItemsCanBePurged() {
        val fakes = fakes()
        val model = fakes.model(ItemShelf.Archived)

        model.requestPurge(model.state.value.rows.first())
        model.confirmPurge()

        assertEquals(0, fakes.source.count("purgeTrashedItem"))
    }

    @Test
    fun restoringNeedsNoConfirmation() {
        val fakes = fakes()
        val model = fakes.model(ItemShelf.Trash)

        model.restore(model.state.value.rows.single())

        assertEquals(listOf("id-Gone"), fakes.source.restored)
        assertTrue(model.state.value.rows.isEmpty())
    }

    @Test
    fun aLockDropsTheRowsAndLateAnswers() {
        val fakes = fakes()
        val model = fakes.model(ItemShelf.Archived)
        assertEquals(2, model.state.value.rows.size)

        fakes.lock()

        assertTrue(model.state.value.rows.isEmpty())
        model.reload()
        assertTrue(model.state.value.rows.isEmpty())
    }

    @Test
    fun aListReadThatFinishesAfterALockIsDropped() {
        val fakes = fakes()
        val gate = CompletableDeferred<Unit>()
        val source = object : VaultsSource by fakes.source {
            override suspend fun archivedItems(vault: String) = gate.await().let { fakes.source.archivedItems(vault) }
        }
        val model = VaultItemsViewModel(fakes.dependencies(source), personal.reference, ItemShelf.Archived)
        model.reload()

        fakes.lock()
        gate.complete(Unit)

        assertTrue(model.state.value.rows.isEmpty())
    }
}
