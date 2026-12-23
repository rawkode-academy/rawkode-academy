package academy.rawkode.dern.ui.components

import academy.rawkode.dern.ui.theme.DernSpacing
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** What a screen puts in the shell's app bar: its title and its own actions. */
@Stable
class ScreenBarContent internal constructor(
    title: String,
    /** Whether the screen is a task to finish or leave, so the shell keeps its own actions out of the way. */
    val task: Boolean,
    actions: (@Composable RowScope.() -> Unit)?,
) {
    /** The screen's title. */
    var title: String by mutableStateOf(title)
        internal set

    /** The screen's actions, drawn before the shell's own. */
    var actions: (@Composable RowScope.() -> Unit)? by mutableStateOf(actions)
        internal set
}

/**
 * The bars of the screens the shell is showing. During a transition two are
 * on screen; the one that came last names the app bar.
 */
@Stable
class ShellBars {
    private val entries = mutableStateListOf<ScreenBarContent>()

    /** The bar to draw, or `null` when the screen names none. */
    val current: ScreenBarContent?
        get() = entries.lastOrNull()

    internal fun add(entry: ScreenBarContent) {
        entries += entry
    }

    internal fun remove(entry: ScreenBarContent) {
        entries -= entry
    }
}

/**
 * The shell's app bar, or `null` where there is none: a pane beside another
 * one, and a screen on its own in a test. [ScreenBar] then draws a header.
 */
val LocalShellBars = staticCompositionLocalOf<ShellBars?> { null }

/**
 * Names the screen it is called from and gives it [actions]. Both go into
 * the shell's one app bar; without one they are drawn in place.
 *
 * The app bar draws [actions] outside the caller's composition, so only a
 * snapshot state read inside them draws them again: hand them what changes
 * through `rememberUpdatedState`. A [task] is finished or left with its own
 * actions: the shell hides its own meanwhile.
 */
@Composable
fun ScreenBar(title: String, task: Boolean = false, actions: (@Composable RowScope.() -> Unit)? = null) {
    val bars = LocalShellBars.current
    if (bars == null) {
        Row(
            modifier = Modifier.fillMaxWidth().heightIn(min = 56.dp)
                .padding(start = DernSpacing.Medium, end = DernSpacing.ExtraExtraSmall),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                title,
                style = MaterialTheme.typography.titleLarge,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f).semantics { heading() },
            )
            actions?.invoke(this)
        }
        return
    }
    val entry = remember(bars, task) { ScreenBarContent(title, task, actions) }
    SideEffect {
        entry.title = title
        entry.actions = actions
    }
    DisposableEffect(bars, entry) {
        bars.add(entry)
        onDispose { bars.remove(entry) }
    }
}
