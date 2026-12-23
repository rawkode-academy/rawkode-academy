package academy.rawkode.dern.ui.icons

import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** Dern's own mark, a padlock, in the theme's colours. Decorative: what stands beside it names Dern. */
@Composable
fun DernMark(modifier: Modifier = Modifier, height: Dp = 72.dp) {
    val shackle = MaterialTheme.colorScheme.onSurface
    val body = MaterialTheme.colorScheme.primary
    val mark = remember(shackle, body) { dernMark(shackle, body) }
    Image(mark, contentDescription = null, modifier = modifier.size(height * MARK_WIDTH / MARK_HEIGHT, height))
}

private const val MARK_WIDTH = 44f
private const val MARK_HEIGHT = 54f

private fun dernMark(shackle: Color, body: Color): ImageVector = ImageVector.Builder(
    name = "DernMark",
    defaultWidth = MARK_WIDTH.dp,
    defaultHeight = MARK_HEIGHT.dp,
    viewportWidth = MARK_WIDTH,
    viewportHeight = MARK_HEIGHT,
).addPath(
    pathData = addPathNodes("M5 23V17a17 17 0 0 1 34 0V23H30V17a8 8 0 0 0 -16 0V23Z"),
    fill = SolidColor(shackle),
).addPath(
    pathData = addPathNodes(
        "M8 19H36Q44 19 44 27V42Q44 53 33 53H11Q0 53 0 42V27Q0 19 8 19Z" +
            "M19 37A6 6 0 1 1 25 37L26.5 44H17.5Z",
    ),
    pathFillType = PathFillType.EvenOdd,
    fill = SolidColor(body),
).build()
