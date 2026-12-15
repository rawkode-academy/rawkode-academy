package academy.rawkode.dern.ui.secure

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.unit.dp

/** The text the shield shows, and its accessibility label. */
const val PRIVACY_SHIELD_LABEL = "Dern protected"

/**
 * An opaque surface that hides whatever is behind it: no blur, no content.
 * The main window and every Dern dialog, sheet and menu draw it.
 */
@Composable
fun PrivacyShield(modifier: Modifier = Modifier) {
    val color = MaterialTheme.colorScheme.surface.copy(alpha = 1f)
    Box(
        modifier = modifier
            .background(color)
            .clearAndSetSemantics { contentDescription = PRIVACY_SHIELD_LABEL },
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = PRIVACY_SHIELD_LABEL,
            style = MaterialTheme.typography.titleMedium,
            color = MaterialTheme.colorScheme.onSurface,
            modifier = Modifier.padding(16.dp),
        )
    }
}

/**
 * Draws [content], or, while [shielded], the [PrivacyShield] in its place:
 * the content is neither drawn nor exposed to accessibility, but stays
 * composed so its state survives a trip to the background.
 */
@Composable
fun ShieldedContent(
    shielded: Boolean,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    Box(modifier) {
        val hidden = if (shielded) {
            Modifier
                .clearAndSetSemantics { }
                .drawWithContent { }
        } else {
            Modifier
        }
        Box(hidden) { content() }
        if (shielded) {
            PrivacyShield(Modifier.matchParentSize())
        }
    }
}

/**
 * The body of every Dern window: hardens the hosting window, reports
 * activity, and shields the content while the app is in the background or
 * once a lock has happened since the window opened.
 */
@Composable
internal fun ProtectedWindowContent(content: @Composable () -> Unit) {
    val protection = LocalWindowProtection.current
    val activity = LocalSessionActivity.current
    HardenHostWindow(protection.captureAllowed)
    val openedAtEpoch = remember { protection.lockEpoch }
    ShieldedContent(
        shielded = protection.shieldVisible || protection.lockEpoch != openedAtEpoch,
        modifier = Modifier.reportSessionActivity(activity),
        content = content,
    )
}
