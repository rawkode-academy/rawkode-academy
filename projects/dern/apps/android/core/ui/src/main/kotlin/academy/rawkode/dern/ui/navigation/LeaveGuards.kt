package academy.rawkode.dern.ui.navigation

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.staticCompositionLocalOf

/**
 * The screens that hold navigation away from themselves, such as an editor
 * with unsaved changes. The unlocked shell owns one per session and sends
 * every way of leaving the current screen through [leave]: its Back
 * button, the system back gesture and the tabs. A lock never asks.
 */
class LeaveGuards {
    private val guards = mutableListOf<Guard>()

    /**
     * Runs [leave] now, or hands it to the screen guarding the top of the
     * stack, which runs it once the user agreed (or never).
     */
    fun leave(leave: () -> Unit) {
        val guard = guards.lastOrNull { it.enabled() }
        if (guard == null) leave() else guard.onLeaveRequested(leave)
    }

    /** True while a screen holds navigation. */
    val holding: Boolean
        get() = guards.any { it.enabled() }

    internal fun add(guard: Guard) {
        guards += guard
    }

    internal fun remove(guard: Guard) {
        guards -= guard
    }

    internal class Guard(val enabled: () -> Boolean, val onLeaveRequested: (leave: () -> Unit) -> Unit)
}

/** The session's [LeaveGuards]; `null` outside the unlocked shell, where nothing is held. */
val LocalLeaveGuards = staticCompositionLocalOf<LeaveGuards?> { null }

/**
 * While [enabled] says so, holds every navigation away from this screen and hands
 * it to [onLeaveRequested], which asks the user and runs `leave` only if
 * they agree. [enabled] is asked when the user leaves, so what was typed
 * just before counts too. The system back gesture needs the screen's own back handler
 * as well.
 */
@Composable
fun LeaveGuard(enabled: () -> Boolean, onLeaveRequested: (leave: () -> Unit) -> Unit) {
    val guards = LocalLeaveGuards.current ?: return
    val currentEnabled by rememberUpdatedState(enabled)
    val currentRequest by rememberUpdatedState(onLeaveRequested)
    DisposableEffect(guards) {
        val guard = LeaveGuards.Guard({ currentEnabled() }) { leave -> currentRequest(leave) }
        guards.add(guard)
        onDispose { guards.remove(guard) }
    }
}
