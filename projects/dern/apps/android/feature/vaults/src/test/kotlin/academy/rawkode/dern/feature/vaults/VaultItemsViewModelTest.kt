package academy.rawkode.dern.feature.vaults

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

/** An item list: filters, Trash restore, and permanent deletion only after a confirmation. */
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
        it.source.items[personal.reference] = listOf(
            itemSummary("Zulu"),
            itemSummary("alpha", favorite = true),
            itemSummary("Archived", archived = true),
        )
        it.source.archived[personal.reference] = listOf(itemSummary("Archived", archived = true))
        it.source.trashed[personal.reference] = listOf(itemSummary("Gone", trashed = true))
    }

    @Test
    fun eachFilterListsItsItemsByName() {
        val fakes = fakes()
        val model = VaultItemsViewModel(fakes.dependencies, personal.reference)
        model.reload()

        assertEquals("personal", model.state.value.title)
        assertTrue(model.state.value.canAddItems)
        assertEquals(listOf("alpha", "Zulu"), model.state.value.rows.map { it.name })

        model.setFilter(ItemFilter.Favourites)
        assertEquals(listOf("alpha"), model.state.value.rows.map { it.name })

        model.setFilter(ItemFilter.Archived)
        assertEquals(listOf("Archived"), model.state.value.rows.map { it.name })

        model.setFilter(ItemFilter.Trash)
        assertEquals(listOf("Gone"), model.state.value.rows.map { it.name })
        assertTrue(model.state.value.rows.single().trashed)
    }

    @Test
    fun aReadOnlyVaultOffersNoNewItem() {
        val fakes = fakes()
        val model = VaultItemsViewModel(fakes.dependencies, vault("shared").reference)
        model.reload()

        assertFalse(model.state.value.canAddItems)
    }

    @Test
    fun allItemsSpanEveryVault() {
        val fakes = fakes()
        fakes.source.index = listOf(searchItem("One", vault = personal.reference), searchItem("Two", trashed = true))
        val model = VaultItemsViewModel(fakes.dependencies, null)
        model.reload()

        assertEquals(ALL_ITEMS_TITLE, model.state.value.title)
        assertEquals(listOf("One"), model.state.value.rows.map { it.name })
        assertEquals("personal", model.state.value.rows.single().vaultName)

        model.setFilter(ItemFilter.Trash)
        assertEquals(listOf("Gone"), model.state.value.rows.map { it.name })
        assertEquals(1, fakes.source.count("allTrashedItems"))
    }

    @Test
    fun purgingNeedsAConfirmation() {
        val fakes = fakes()
        val model = VaultItemsViewModel(fakes.dependencies, personal.reference)
        model.setFilter(ItemFilter.Trash)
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
        val model = VaultItemsViewModel(fakes.dependencies, personal.reference)
        model.reload()

        model.requestPurge(model.state.value.rows.first())
        model.confirmPurge()

        assertEquals(0, fakes.source.count("purgeTrashedItem"))
    }

    @Test
    fun restoringNeedsNoConfirmation() {
        val fakes = fakes()
        val model = VaultItemsViewModel(fakes.dependencies, personal.reference)
        model.setFilter(ItemFilter.Trash)

        model.restore(model.state.value.rows.single())

        assertEquals(listOf("id-Gone"), fakes.source.restored)
        assertTrue(model.state.value.rows.isEmpty())
    }

    @Test
    fun aLockDropsTheRowsAndLateAnswers() {
        val fakes = fakes()
        val model = VaultItemsViewModel(fakes.dependencies, personal.reference)
        model.reload()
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
            override suspend fun items(vault: String) = gate.await().let { fakes.source.items(vault) }
        }
        val model = VaultItemsViewModel(VaultsDependencies(source, fakes.lockEpoch, fakes.picker, fakes.links), personal.reference)
        model.reload()

        fakes.lock()
        gate.complete(Unit)

        assertTrue(model.state.value.rows.isEmpty())
    }
}
