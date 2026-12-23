package academy.rawkode.dern.ui.components

import academy.rawkode.dern.ui.theme.DernSpacing
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.compositionLocalOf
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
    /** Whether the screen is a task to finish or leave, such as an editor. */
    val task: Boolean,
    titleContent: (@Composable () -> Unit)?,
    actions: (@Composable RowScope.() -> Unit)?,
    hidden: Boolean,
) {
    /** The screen's title. */
    var title: String by mutableStateOf(title)
        internal set

    /** What is drawn in place of [title], such as a menu that is the title too. */
    var titleContent: (@Composable () -> Unit)? by mutableStateOf(titleContent)
        internal set

    /** The screen's actions. */
    var actions: (@Composable RowScope.() -> Unit)? by mutableStateOf(actions)
        internal set

    /** Whether the screen needs the bar's room for now, as a search does. */
    var hidden: Boolean by mutableStateOf(hidden)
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
 * What the shell can do for the screen it shows: the first screen of a tab
 * offers these where they fit it.
 */
@Immutable
class ShellCommands(
    /** Locks Dern now. */
    val lock: () -> Unit,
    /** Checks the vaults for changes; `null` where there is no sync. */
    val refresh: (() -> Unit)? = null,
)

/** The shell's commands, or `null` where there is no shell. */
val LocalShellCommands = compositionLocalOf<ShellCommands?> { null }

/**
 * Names the screen it is called from and gives it [actions]. Both go into
 * the shell's one app bar; without one they are drawn in place.
 *
 * The app bar draws [actions] outside the caller's composition, so only a
 * snapshot state read inside them draws them again: hand them what changes
 * through `rememberUpdatedState`. The same goes for [titleContent], drawn in
 * place of [title]. A [task] is finished or left with its own actions. While
 * [hidden] there is no bar.
 */
@Composable
fun ScreenBar(
    title: String,
    task: Boolean = false,
    titleContent: (@Composable () -> Unit)? = null,
    hidden: Boolean = false,
    actions: (@Composable RowScope.() -> Unit)? = null,
) {
    val bars = LocalShellBars.current
    if (bars == null) {
        if (hidden) return
        Row(
            modifier = Modifier.fillMaxWidth().heightIn(min = 56.dp)
                .padding(start = DernSpacing.Medium, end = DernSpacing.ExtraExtraSmall),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.weight(1f)) { if (titleContent != null) titleContent() else ScreenTitle(title) }
            actions?.invoke(this)
        }
        return
    }
    val entry = remember(bars, task) { ScreenBarContent(title, task, titleContent, actions, hidden) }
    SideEffect {
        entry.title = title
        entry.titleContent = titleContent
        entry.actions = actions
        entry.hidden = hidden
    }
    DisposableEffect(bars, entry) {
        bars.add(entry)
        onDispose { bars.remove(entry) }
    }
}

/** The title of a tab's first screen. */
@Composable
fun ScreenTitle(title: String, modifier: Modifier = Modifier) {
    Text(
        title,
        style = MaterialTheme.typography.headlineSmall,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
        modifier = modifier.semantics { heading() },
    )
}
