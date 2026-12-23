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
import androidx.compose.ui.unit.dp

/**
 * How strong a generated or typed secret is: [level] as Rust names it
 * (`weak`, `fair`, `good` or `strong`), as a bar of four steps and a word.
 */
@Composable
fun StrengthBar(level: String, modifier: Modifier = Modifier) {
    val colors = LocalDernSemanticColors.current
    val (steps, color) = when (level) {
        "weak" -> 1 to colors.danger
        "fair" -> 2 to colors.warning
        "good" -> 3 to colors.info
        else -> STRENGTH_STEPS to colors.success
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
        Text(level.replaceFirstChar { it.uppercase() }, style = MaterialTheme.typography.labelLarge, color = color)
    }
}

private const val STRENGTH_STEPS = 4
