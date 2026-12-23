package academy.rawkode.dern.ui.navigation

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** A screen with unsaved changes holds navigation away from it until the user decides. */
@RunWith(AndroidJUnit4::class)
class LeaveGuardsTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun withoutAGuardLeavingRunsAtOnce() {
        var left = 0
        LeaveGuards().leave { left++ }
        assertEquals(1, left)
    }

    @Test
    fun anEnabledGuardHoldsTheLeaveUntilItRunsIt() {
        val guards = LeaveGuards()
        var enabled by mutableStateOf(false)
        var shown by mutableStateOf(true)
        var held: (() -> Unit)? = null
        compose.setContent {
            CompositionLocalProvider(LocalLeaveGuards provides guards) {
                if (shown) LeaveGuard(enabled = { enabled }) { leave -> held = leave }
            }
        }
        var left = 0

        guards.leave { left++ }
        assertEquals("a disabled guard lets it go", 1, left)

        // Asked when leaving, before the screen draws again.
        enabled = true
        assertTrue(guards.holding)
        guards.leave { left++ }
        assertEquals("held, not run", 1, left)
        held!!.invoke()
        assertEquals(2, left)

        shown = false
        compose.waitForIdle()
        assertFalse("a guard leaves with its screen", guards.holding)
        guards.leave { left++ }
        assertEquals(3, left)
    }
}
