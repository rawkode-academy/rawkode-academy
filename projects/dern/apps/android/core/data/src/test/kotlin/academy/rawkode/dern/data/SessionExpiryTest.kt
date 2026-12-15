package academy.rawkode.dern.data

import academy.rawkode.dern.core.DernException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

/**
 * An expired sign-in while unlocked reaches the shell as an event that
 * carries the lock epoch the call started in, so the banner shows for this
 * session only; other failures say nothing.
 */
class SessionExpiryTest {
    @Test
    fun anExpiredSignInIsAnnouncedWithItsEpoch() {
        val fakes = Fakes(
            clientBehaviour = mapOf(
                "vaults" to { _ -> throw DernException.SessionExpired("Your sign-in session expired.") },
            ),
        )
        fakes.lock.epoch.value = 4
        val repository = fakes.repository(Dispatchers.Unconfined)

        val announced = runBlocking {
            val expiry = async(Dispatchers.Unconfined) { repository.sessionExpiries.first() }
            try {
                repository.vaults()
                fail("the call must fail")
            } catch (e: DernFailure.SessionExpired) {
                assertTrue(e.userMessage.contains("expired"))
            }
            expiry.await()
        }

        assertEquals(4L, announced)
    }

    @Test
    fun otherFailuresAnnounceNothing() {
        val fakes = Fakes(
            clientBehaviour = mapOf("vaults" to { _ -> throw DernException.Failed("the PDS is down") }),
        )
        val repository = fakes.repository(Dispatchers.Unconfined)

        val announced = runBlocking {
            val expiry = async(Dispatchers.Unconfined) { withTimeoutOrNull(200) { repository.sessionExpiries.first() } }
            try {
                repository.vaults()
            } catch (_: DernFailure.Failed) {
            }
            expiry.await()
        }

        assertNull(announced)
    }
}
