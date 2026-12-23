package academy.rawkode.dern.ui.components

import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.theme.DernRadius
import academy.rawkode.dern.ui.theme.DernSpacing
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp

/** How serious a [Callout] is. */
enum class CalloutTone {
    /** Something worth knowing. */
    Neutral,

    /** Something the user should act on. */
    Danger,
}

/** A note set apart from the content around it, with an icon and an optional [action] below. */
@Composable
fun Callout(
    text: String,
    modifier: Modifier = Modifier,
    tone: CalloutTone = CalloutTone.Neutral,
    icon: ImageVector = if (tone == CalloutTone.Danger) DernIcons.Warning else DernIcons.Info,
    action: (@Composable () -> Unit)? = null,
) {
    val scheme = MaterialTheme.colorScheme
    val danger = tone == CalloutTone.Danger
    Surface(
        modifier = modifier.fillMaxWidth(),
        shape = RoundedCornerShape(DernRadius.Large),
        color = if (danger) scheme.errorContainer else scheme.surfaceContainerHigh,
        contentColor = if (danger) scheme.onErrorContainer else scheme.onSurfaceVariant,
    ) {
        Row(
            modifier = Modifier.padding(DernSpacing.Medium),
            horizontalArrangement = Arrangement.spacedBy(DernSpacing.Small),
        ) {
            Icon(icon, contentDescription = null, modifier = Modifier.size(20.dp))
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(DernSpacing.Small)) {
                Text(text, style = MaterialTheme.typography.bodyMedium)
                action?.invoke()
            }
        }
    }
}

/** What a screen shows in place of a list with nothing in it. */
@Composable
fun EmptyState(
    icon: ImageVector,
    title: String,
    modifier: Modifier = Modifier,
    text: String? = null,
    action: (@Composable () -> Unit)? = null,
) {
    val scheme = MaterialTheme.colorScheme
    Column(
        modifier = modifier.fillMaxWidth().padding(horizontal = DernSpacing.ExtraLarge, vertical = 40.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(DernSpacing.ExtraSmall),
    ) {
        Box(
            modifier = Modifier.padding(bottom = DernSpacing.ExtraSmall).size(64.dp).clip(CircleShape)
                .background(scheme.secondaryContainer),
            contentAlignment = Alignment.Center,
        ) {
            Icon(icon, contentDescription = null, tint = scheme.onSecondaryContainer, modifier = Modifier.size(32.dp))
        }
        Text(title, style = MaterialTheme.typography.titleMedium, textAlign = TextAlign.Center)
        if (text != null) {
            Text(
                text,
                style = MaterialTheme.typography.bodyMedium,
                color = scheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
            )
        }
        action?.invoke()
    }
}
