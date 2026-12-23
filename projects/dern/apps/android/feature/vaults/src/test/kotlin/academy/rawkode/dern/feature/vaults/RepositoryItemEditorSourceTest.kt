package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.AttachmentSummary
import academy.rawkode.dern.core.DernClientInterface
import academy.rawkode.dern.core.OutboxFlushSummary
import academy.rawkode.dern.core.PendingWriteSummary
import academy.rawkode.dern.core.RichItemInput
import academy.rawkode.dern.data.AutofillCaches
import academy.rawkode.dern.data.ClientHandle
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.data.DeviceKeyStorage
import academy.rawkode.dern.data.EditedItem
import academy.rawkode.dern.data.PendingApprovals
import academy.rawkode.dern.data.RecoveryCeremonies
import academy.rawkode.dern.data.SignInLauncher
import academy.rawkode.dern.data.SyncScheduler
import java.lang.reflect.Proxy
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The editor's save over the real [DernRepository]: it is one
 * `queueOfflineWrite` ("save"), after which the repository schedules the
 * sync and clears the autofill login index (`LoginIndex.clear`).
 */
class RepositoryItemEditorSourceTest {
    private val events = mutableListOf<String>()
    private val write = PendingWriteSummary("write", VAULT, "Personal", "forge", "Forge", "save", null, 0uL, null)
    private var waiting = emptyList<PendingWriteSummary>()

    private val client = Proxy.newProxyInstance(
        DernClientInterface::class.java.classLoader,
        arrayOf(DernClientInterface::class.java),
    ) { _, method, arguments ->
        val name = method.name.substringBefore('-')
        events += name
        when (name) {
            "queueOfflineWrite" -> {
                events += "opKind=${arguments[3]} itemId=${arguments[1]} version=${arguments[2]}"
                write
            }
            "flushOutbox" -> OutboxFlushSummary(0u, 0u, 0u, emptyList(), emptyList())
            "pendingWrites" -> waiting
            "uploadAttachment" -> {
                events += "item=${arguments[1]} file=${arguments[2]}"
                AttachmentSummary("blob", "codes.txt", "text/plain", 1uL)
            }
            else -> error("unexpected client call $name")
        }
    } as DernClientInterface

    private val repository = DernRepository(
        handle = ClientHandle { client },
        lock = FakeLockController(),
        autofillCaches = AutofillCaches { events += "LoginIndex.clear" },
        sync = object : SyncScheduler {
            override val syncChanges: Flow<Unit> = emptyFlow()
            override fun scheduleSync() {
                events += "scheduleSync"
            }
        },
        deviceKeys = DeviceKeyStorage { error("no device key here") },
        signIn = object : SignInLauncher {
            override fun open(url: String) = error("no sign-in here")
            override fun signInEnded() = Unit
        },
        recovery = RecoveryCeremonies { error("no recovery here") },
        approvals = PendingApprovals(FakeLockController()),
        io = Dispatchers.Unconfined,
    )

    private val input = RichItemInput(
        name = "Forge",
        kind = "#Login",
        fields = emptyList(),
        notes = null,
        tags = emptyList(),
        favorite = false,
        archived = false,
        urls = emptyList(),
        sections = emptyList(),
    )

    @Test
    fun aSaveQueuesAnOfflineWriteThenSchedulesTheSyncAndClearsTheLoginIndex() {
        runBlocking { RepositoryItemEditorSource(repository).save("at:space/other", EditedItem(VAULT, "forge", 3uL), input) }

        assertEquals(
            listOf("queueOfflineWrite", "opKind=save itemId=forge version=3", "LoginIndex.clear", "scheduleSync"),
            events,
        )
    }

    @Test
    fun aNewItemIsQueuedWithoutAnIdentifier() {
        runBlocking { RepositoryItemEditorSource(repository).save(VAULT, null, input) }

        assertEquals("opKind=save itemId=null version=null", events[1])
    }

    @Test
    fun aWriteIsPublishedOnlyOnceItLeftTheOutbox() {
        val source = RepositoryItemEditorSource(repository)

        assertTrue(runBlocking { source.publish(write) })
        waiting = listOf(write)
        assertFalse("offline, or in conflict", runBlocking { source.publish(write) })
    }

    @Test
    fun aFileGoesToTheItemThatWasSaved() {
        runBlocking { RepositoryItemEditorSource(repository).attach(write, "codes.txt", "text/plain", byteArrayOf(1)) }

        assertTrue("item=forge file=codes.txt" in events)
    }
}
