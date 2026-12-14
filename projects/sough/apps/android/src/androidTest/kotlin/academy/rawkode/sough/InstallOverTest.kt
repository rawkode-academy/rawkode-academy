package academy.rawkode.sough

import androidx.activity.compose.setContent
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

    private fun verifyStorage() {
        check(app.packageName == "academy.rawkode.sough.migration")
        val store = BriefingStorage(app)
        assertEquals("synthetic-local-value", store.readKey())
        assertEquals("synthetic-gemini", store.readKey(BriefingStorage.Provider.GEMINI))
        assertEquals("firstFixture", store.voices()["first"])
        assertEquals("secondFixture", store.voices()["second"])
        assertFalse(store.autoEnabled())
        assertEquals("fixture", app.getSharedPreferences("article_priority", 0).getString("prompt", null))
        assertEquals("nord", app.getSharedPreferences("sough_appearance_prefs", 0).getString("themePreset", null))
        assertEquals(360, app.feedRefresh.minutes)
        val scheduler = app.getSystemService(android.app.job.JobScheduler::class.java)!!
        val job = scheduler.getPendingJob(FeedRefreshScheduler.JOB_ID)!!
        assertTrue(job.isPersisted)
        assertEquals(360, job.extras.getInt("minutes"))
        runBlocking {
            val client = app.client
            assertTrue(client.accountStatus().signedIn)
            assertEquals("fixture.example", client.accountStatus().handle)
            assertEquals(1740000000L, client.caughtUpThrough())
            assertEquals(2, client.listSubscriptions().size)
            assertEquals("Field notes", client.listFolders().single().name)
            val saved = client.savedItems().single()
            assertTrue(saved.bookmark && saved.readLater)
            val queue = client.listQueue()
            assertEquals(listOf("Test tone", "Second tone"), queue.map { it.title })
            assertEquals(saved.id, queue.first().id)
            assertTrue(java.io.File(queue.first().downloadedPath!!).isFile)
        }
    }

    @Test fun verifyAfterRestart() {
        verifyStorage()
        runBlocking { assertTrue(app.client.listQueue().first().positionMs.toLong() > 1500L) }
        openQueue()
        ui.onNodeWithText("Library").performClick()
        waitFor("Sound check")
        ui.onNodeWithText("Sound check").performClick()
        waitFor("Archive tone")
        ui.onNodeWithText("New").performClick()
        waitFor("Test tone")
        ui.onNodeWithText("Archive tone").assertDoesNotExist()
        ui.onNodeWithText("Played").performClick()
        waitFor("Archive tone")
        ui.onNodeWithText("Test tone").assertDoesNotExist()
        ui.onNodeWithContentDescription("Back").performClick()
        ui.onNodeWithText("Settings").performClick()
        waitFor("Account and sync")
        ui.onNodeWithContentDescription("Add feed").assertDoesNotExist()
        ui.onNodeWithText("Catch up").performScrollTo().performClick()
        ui.onNodeWithText("1 day").assertExists()

        // Exercise the real form against a recording callback, never a live PDS.
        var submitted: String? = null
        ui.activityRule.scenario.onActivity { activity ->
            activity.setContent {
                androidx.compose.material3.MaterialTheme {
                    androidx.compose.foundation.layout.Column {
                        SignInForm(true, false, null, {}) { submitted = it }
                    }
                }
            }
        }
        val field = ui.onNode(hasSetTextAction())
        field.performTextInput("bad handle")
        ui.onNodeWithText("Sign in").performClick()
        ui.onNodeWithText("Enter a handle like name.example or a DID.").assertExists()
        ui.runOnIdle { assertNull(submitted) }
        field.performTextReplacement("@name. example")
        field.performImeAction()
        ui.runOnIdle { assertEquals("name.example", submitted) }
    }

    private fun openQueue() {
        // The label and badge are separate children of the same tab.
        val queue = hasClickAction() and hasAnyDescendant(hasText("Up Next")) and
            hasAnyDescendant(hasText("2"))
        ui.waitUntil(30_000) {
            ui.onAllNodes(queue, useUnmergedTree = true).fetchSemanticsNodes().size == 1
        }
        ui.onNode(queue, useUnmergedTree = true).assertIsDisplayed().performClick()
        waitFor("Test tone")
        waitFor("Second tone")
        ui.onNode(queue, useUnmergedTree = true).assertIsSelected()
    }

    private fun toggleFirstEpisode(action: String) {
        // Match the queued row, excluding both the mini player and the second episode.
        val row = hasClickAction() and hasAnyDescendant(hasText("Test tone")) and
            hasAnyDescendant(hasText("Downloaded", substring = true))
        val button = hasClickAction() and isEnabled() and hasAnyAncestor(row) and
            hasAnyDescendant(hasContentDescription(action))
        ui.waitUntil(30_000) {
            ui.onAllNodes(button, useUnmergedTree = true).fetchSemanticsNodes().size == 1
        }
        ui.onNode(button, useUnmergedTree = true).assertIsDisplayed().performClick()
    }

    private fun waitFor(text: String) {
        ui.waitUntil(180_000) { ui.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }
    }

    @Test fun verifyAfterReinstall() {
        verifyStorage()
        runBlocking { assertEquals(1500L, app.client.listQueue().first().positionMs.toLong()) }
        waitFor("Offline article")
        ui.onNodeWithText("Offline article").performClick()
        waitFor("Read without a connection")
        ui.activityRule.scenario.recreate()
        waitFor("Read without a connection")
        ui.onNodeWithContentDescription("Back").performClick()
        openQueue()
        toggleFirstEpisode("Play")
        ui.waitUntil(30_000) {
            ui.onAllNodesWithContentDescription("Pause").fetchSemanticsNodes().isNotEmpty()
        }
        Thread.sleep(1500)
        toggleFirstEpisode("Pause")
        ui.waitUntil(120_000) {
            runBlocking { app.client.listQueue().first().positionMs.toLong() > 1500L }
        }
    }
}
