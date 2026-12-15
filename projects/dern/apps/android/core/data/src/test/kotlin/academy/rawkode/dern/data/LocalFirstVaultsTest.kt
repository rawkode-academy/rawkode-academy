package academy.rawkode.dern.data

import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.VaultSummary
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.take
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Test

/** Vaults load local-first: the cache at once, then the verified list, again after every sync. */
class LocalFirstVaultsTest {
    private fun vault(name: String) = VaultSummary(
        reference = "at:space/$name",
        name = name,
        owner = "did:plc:owner",
        itemCount = 0u,
        warnings = emptyList(),
        role = "owner",
    )

    @Test
    fun theCacheComesFirstThenTheVerifiedListThenEachSync() = runBlocking {
        var verifications = 0
        val fakes = Fakes(
            clientBehaviour = mapOf(
                "cachedVaults" to { _ -> listOf(vault("cached")) },
                "vaults" to { _ -> verifications += 1; listOf(vault("verified-$verifications")) },
            ),
        )
        val repository = fakes.repository(Dispatchers.Unconfined)
        val lists = async { withTimeout(5_000) { repository.observeVaults().take(3).toList() } }
        fakes.syncChanges.subscriptionCount.first { it > 0 }
        while (verifications < 1) kotlinx.coroutines.yield()
        fakes.syncChanges.emit(Unit)
        val names = lists.await().map { list -> list.verified to list.vaults.single().name }
        assertEquals(listOf(false to "cached", true to "verified-1", true to "verified-2"), names)
        assertEquals(listOf("clearLoginIndex", "clearLoginIndex"), fakes.recorder.hookNames())
    }

    @Test
    fun aFailedCacheReadIsSkipped() = runBlocking {
        val fakes = Fakes(
            clientBehaviour = mapOf(
                "cachedVaults" to { _ -> throw DernException.Failed("no cache yet") },
                "vaults" to { _ -> listOf(vault("verified")) },
            ),
        )
        val repository = fakes.repository(Dispatchers.Unconfined)
        val first = withTimeout(5_000) { repository.observeVaults().take(1).toList() }.single()
        assertEquals(true to "verified", first.verified to first.vaults.single().name)
    }

    @Test
    fun aRefreshElsewhereReachesTheObserverWithoutASecondVerification() = runBlocking {
        var verifications = 0
        val fakes = Fakes(
            clientBehaviour = mapOf(
                "cachedVaults" to { _ -> throw DernException.Failed("no cache yet") },
                "vaults" to { _ -> verifications += 1; listOf(vault("verified-$verifications")) },
            ),
        )
        val repository = fakes.repository(Dispatchers.Unconfined)
        val changes = async { withTimeout(5_000) { repository.outboxChanges.first() } }
        val lists = async { withTimeout(5_000) { repository.observeVaults().take(2).toList() } }
        while (verifications < 1) kotlinx.coroutines.yield()

        // The app bar's Refresh.
        repository.vaults()

        val names = lists.await().map { list -> list.verified to list.vaults.single().name }
        assertEquals(listOf(true to "verified-1", true to "verified-2"), names)
        assertEquals("one verification per list", 2, verifications)
        changes.await()
    }
}
