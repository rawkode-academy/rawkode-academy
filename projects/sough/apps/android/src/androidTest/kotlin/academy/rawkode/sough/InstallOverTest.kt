package academy.rawkode.sough

import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import kotlinx.coroutines.runBlocking
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test

/** Run only with scripts/test-compose-device.sh on a fresh disposable emulator. */
class InstallOverTest {
    @get:Rule val ui = createAndroidComposeRule<MainActivity>()

    private val app get() = ui.activity.application as SoughApplication

    @Test fun seedKey() {
        check(app.packageName == "academy.rawkode.sough.compose")
        val store = BriefingStorage(app)
        check(!store.hasKey())
        store.setKey("synthetic-local-value")
    }

    private fun waitFor(text: String) {
        ui.waitUntil(60_000) { ui.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }
    }

    @Test fun verifyAfterReinstall() {
        assertEquals("synthetic-local-value", BriefingStorage(app).readKey())
        runBlocking {
            val client = app.client
            assertEquals(2, client.listSubscriptions().size)
            assertEquals("Field notes", client.listFolders().single().name)
            val saved = client.savedItems().single()
            assertTrue(saved.bookmark && saved.readLater)
            val episode = client.listQueue().single()
            assertEquals(saved.id, episode.id)
            assertEquals(1500L, episode.positionMs.toLong())
        }
        waitFor("Offline article")
        ui.onNodeWithText("Offline article").performClick()
        waitFor("Read without a connection")
        ui.activityRule.scenario.recreate()
        waitFor("Read without a connection")
        ui.onNodeWithText("Back").performClick()
        ui.onNodeWithText("Up Next (1)").performClick()
        ui.waitUntil(60_000) {
            ui.onAllNodes(hasText("Play") and isEnabled()).fetchSemanticsNodes().isNotEmpty()
        }
        ui.onNodeWithText("Play").performClick()
        waitFor("Pause")
        ui.onAllNodesWithText("Pause").onFirst().performClick()
        ui.waitUntil(30_000) {
            runBlocking { app.client.listQueue().single().positionMs.toLong() > 1500L }
        }
    }
}
