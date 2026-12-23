package academy.rawkode.dern.ui.components

import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.theme.DernRadius
import academy.rawkode.dern.ui.theme.DernSpacing
import academy.rawkode.dern.ui.theme.LocalDernMetrics
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/**
 * The shape of row [index] of [count] in a group, whose outer corners are
 * round. For lazy lists, which cannot wrap their rows in a [DernGroup].
 */
fun groupShape(index: Int, count: Int): Shape {
    val top = if (index == 0) DernRadius.Panel else 0.dp
    val bottom = if (index == count - 1) DernRadius.Panel else 0.dp
    return RoundedCornerShape(topStart = top, topEnd = top, bottomStart = bottom, bottomEnd = bottom)
}

/** The heading above a group of rows, with an optional [action] at its end. */
@Composable
fun SectionHeader(text: String, modifier: Modifier = Modifier, action: (@Composable () -> Unit)? = null) {
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 28.dp)
            .padding(horizontal = DernSpacing.ExtraExtraSmall)
            .padding(bottom = DernSpacing.ExtraExtraSmall),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text,
            style = MaterialTheme.typography.titleSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.weight(1f).semantics { heading() },
        )
        action?.invoke()
    }
}

/** Related rows drawn as one panel, under an optional [title]. */
@Composable
fun DernGroup(modifier: Modifier = Modifier, title: String? = null, content: @Composable ColumnScope.() -> Unit) {
    Column(modifier.fillMaxWidth()) {
        if (title != null) SectionHeader(title)
        Column(
            modifier = Modifier.fillMaxWidth()
                .clip(RoundedCornerShape(DernRadius.Panel))
                .background(MaterialTheme.colorScheme.surfaceContainer)
                .padding(vertical = DernSpacing.ExtraExtraSmall),
            content = content,
        )
    }
}

/** The line between two fields of a [DernGroup]. */
@Composable
fun GroupDivider() {
    HorizontalDivider(
        modifier = Modifier.padding(horizontal = DernSpacing.Medium),
        color = MaterialTheme.colorScheme.outlineVariant,
    )
}

/** A block of a [DernGroup] that is not a plain row, such as a field with its value. */
@Composable
fun GroupPanel(
    modifier: Modifier = Modifier,
    shape: Shape = RectangleShape,
    contentPadding: PaddingValues = PaddingValues(horizontal = DernSpacing.Medium, vertical = DernSpacing.Small),
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(MaterialTheme.colorScheme.surfaceContainer)
            .padding(contentPadding),
        content = content,
    )
}

/**
 * One row of a list or a [DernGroup]: something at its start (see [RowIcon]),
 * a [title], what explains it, and something at its end: [trailing] for what
 * is only looked at, [action] for buttons, whose own margins line up with it.
 * [onClick] makes the whole row the target; [destructive] colours it as a
 * dangerous action, and [titleMatch] is the part of the title a search
 * found. A [plain] row lies on the screen itself, not on a panel.
 */
@Composable
fun DernRow(
    title: String,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
    shape: Shape = RectangleShape,
    plain: Boolean = false,
    enabled: Boolean = true,
    destructive: Boolean = false,
    selected: Boolean = false,
    titleMaxLines: Int = 1,
    subtitleMaxLines: Int = 2,
    titleMatch: IntRange? = null,
    onClick: (() -> Unit)? = null,
    leading: (@Composable () -> Unit)? = null,
    trailing: (@Composable () -> Unit)? = null,
    action: (@Composable () -> Unit)? = null,
    below: (@Composable ColumnScope.() -> Unit)? = null,
) {
    val click = if (onClick == null) Modifier else Modifier.clickable(enabled = enabled, onClick = onClick)
    RowFrame(modifier.rowSurface(shape, selected, plain).then(click), enabled, endsWithButton = action != null) {
        RowBody(
            title,
            subtitle,
            destructive,
            titleMaxLines,
            subtitleMaxLines,
            leading,
            trailing ?: action,
            below,
            selected,
            titleMatch,
            textPadding = if (action != null) TextBesideButton else 0.dp,
        )
    }
}

/** A [DernRow] with a switch: the whole row turns it on and off. */
@Composable
fun SwitchRow(
    title: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
    enabled: Boolean = true,
    icon: ImageVector? = null,
) {
    RowFrame(
        modifier.rowSurface(RectangleShape, selected = false)
            .toggleable(checked, enabled = enabled, role = Role.Switch, onValueChange = onCheckedChange),
        enabled,
    ) {
        RowBody(
            title,
            subtitle,
            destructive = false,
            titleMaxLines = 2,
            subtitleMaxLines = Int.MAX_VALUE,
            leading = icon?.let { { RowIcon(it) } },
            trailing = { Switch(checked = checked, onCheckedChange = null, enabled = enabled) },
            below = null,
        )
    }
}

/** A [DernRow] with a radio button: one choice of several. */
@Composable
fun ChoiceRow(
    title: String,
    selected: Boolean,
    onSelect: () -> Unit,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
    enabled: Boolean = true,
    trailing: (@Composable () -> Unit)? = null,
) {
    RowFrame(
        modifier.rowSurface(RectangleShape, selected = false)
            .selectable(selected, enabled = enabled, role = Role.RadioButton, onClick = onSelect),
        enabled,
    ) {
        RowBody(
            title,
            subtitle,
            destructive = false,
            titleMaxLines = 2,
            subtitleMaxLines = Int.MAX_VALUE,
            leading = { RadioButton(selected = selected, onClick = null, enabled = enabled) },
            trailing = trailing,
            below = null,
        )
    }
}

/** A value under its [label], with its [buttons] beside both. */
@Composable
fun LabelledValue(
    label: String?,
    modifier: Modifier = Modifier,
    buttons: @Composable RowScope.() -> Unit = {},
    value: @Composable () -> Unit,
) {
    Row(modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            if (label != null) {
                Text(
                    label,
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            value()
        }
        buttons()
    }
}

/** The icon at the start of a row. */
@Composable
fun RowIcon(icon: ImageVector, tint: Color = MaterialTheme.colorScheme.onSurfaceVariant) {
    // Decorative: the row's title says what it is.
    Icon(icon, contentDescription = null, tint = tint, modifier = Modifier.size(22.dp))
}

/** The arrow at the end of a row that opens another screen. */
@Composable
fun RowChevron() {
    Icon(DernIcons.ChevronRight, contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
private fun Modifier.rowSurface(shape: Shape, selected: Boolean, plain: Boolean = false): Modifier {
    val scheme = MaterialTheme.colorScheme
    val color = when {
        selected -> scheme.primaryContainer
        plain -> Color.Transparent
        else -> scheme.surfaceContainer
    }
    return clip(shape).background(color)
}

@Composable
private fun RowFrame(
    modifier: Modifier,
    enabled: Boolean,
    endsWithButton: Boolean = false,
    content: @Composable () -> Unit,
) {
    val metrics = LocalDernMetrics.current
    // A button is as tall as its touch target: it needs no room of its own.
    val vertical = if (endsWithButton) 0.dp else metrics.rowPadding
    Box(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = if (endsWithButton) metrics.tile + metrics.rowPadding * 2 else metrics.row)
            .padding(start = DernSpacing.Medium, end = if (endsWithButton) ButtonEnd else DernSpacing.Medium)
            .padding(vertical = vertical)
            .alpha(if (enabled) 1f else DISABLED_ALPHA),
        contentAlignment = Alignment.CenterStart,
    ) { content() }
}

/** A button's touch target is 12 dp wider than its icon on each side: this puts the icon at the usual margin. */
private val ButtonEnd = 4.dp

/** What keeps text of several lines off the edges of a row that has no room of its own. */
private val TextBesideButton = 6.dp

private const val DISABLED_ALPHA = 0.5f

@Composable
private fun RowBody(
    title: String,
    subtitle: String?,
    destructive: Boolean,
    titleMaxLines: Int,
    subtitleMaxLines: Int,
    leading: (@Composable () -> Unit)?,
    trailing: (@Composable () -> Unit)?,
    below: (@Composable ColumnScope.() -> Unit)?,
    selected: Boolean = false,
    titleMatch: IntRange? = null,
    textPadding: Dp = 0.dp,
) {
    val scheme = MaterialTheme.colorScheme
    Row(
        // Beside a tall row the icon belongs to the title.
        verticalAlignment = if (below == null) Alignment.CenterVertically else Alignment.Top,
        horizontalArrangement = Arrangement.spacedBy(LocalDernMetrics.current.rowGap),
    ) {
        leading?.invoke()
        Column(Modifier.weight(1f).padding(vertical = textPadding)) {
            Text(
                buildAnnotatedString {
                    append(title)
                    if (titleMatch != null) {
                        addStyle(SpanStyle(color = scheme.primary), titleMatch.first, titleMatch.last + 1)
                    }
                },
                style = MaterialTheme.typography.bodyLarge.copy(fontWeight = FontWeight.Medium),
                color = when {
                    destructive -> scheme.error
                    selected -> scheme.onPrimaryContainer
                    else -> scheme.onSurface
                },
                maxLines = titleMaxLines,
                overflow = TextOverflow.Ellipsis,
            )
            if (subtitle != null) {
                Text(
                    subtitle,
                    style = MaterialTheme.typography.bodyMedium,
                    color = if (selected) scheme.onPrimaryContainer else scheme.onSurfaceVariant,
                    maxLines = subtitleMaxLines,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            below?.invoke(this)
        }
        trailing?.invoke()
    }
}
