package academy.rawkode.dern.ui.components

import academy.rawkode.dern.ui.theme.LocalDernSemanticColors
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp

/**
 * How strong a generated or typed secret is: [level] as Rust names it
 * (`weak`, `fair`, `good` or `strong`), as a bar of four steps and a word.
 */
@Composable
fun StrengthBar(level: String, modifier: Modifier = Modifier) {
    val color = strengthColor(level)
    val steps = when (level) {
        "weak" -> 1
        "fair" -> 2
        "good" -> 3
        else -> STRENGTH_STEPS
    }
    Row(
        modifier = modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            repeat(STRENGTH_STEPS) { step ->
                Box(
                    Modifier
                        .weight(1f)
                        .height(4.dp)
                        .clip(CircleShape)
                        .background(if (step < steps) color else MaterialTheme.colorScheme.outlineVariant),
                )
            }
        }
        Text(strengthLabel(level), style = MaterialTheme.typography.labelLarge, color = color)
    }
}

/** The word for a strength [level]. */
fun strengthLabel(level: String): String =
    if (level == "strong") "Very strong" else level.replaceFirstChar { it.uppercase() }

/** The colour of a strength [level]. */
@Composable
fun strengthColor(level: String): Color {
    val colors = LocalDernSemanticColors.current
    return when (level) {
        "weak" -> colors.danger
        "fair" -> colors.warning
        "good" -> colors.info
        else -> MaterialTheme.colorScheme.primary
    }
}

private const val STRENGTH_STEPS = 4
