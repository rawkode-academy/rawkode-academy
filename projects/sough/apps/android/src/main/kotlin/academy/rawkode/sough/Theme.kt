package academy.rawkode.sough

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.runtime.Composable
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontVariation
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

// Rawkode type: Besley for headings, Figtree for text. Both are variable fonts bundled under res/font.
@OptIn(androidx.compose.ui.text.ExperimentalTextApi::class)
private fun family(res: Int, vararg weights: Int) = FontFamily(weights.map {
    Font(res, FontWeight(it), variationSettings = FontVariation.Settings(FontVariation.weight(it)))
})

internal val Besley = family(R.font.besley, 400, 500, 600, 700)
internal val Figtree = family(R.font.figtree, 400, 500, 600, 700)

private fun typography(): Typography {
    val base = Typography()
    fun TextStyle.heading() = copy(fontFamily = Besley, fontWeight = FontWeight.SemiBold)
    fun TextStyle.text(weight: FontWeight? = null) = copy(fontFamily = Figtree, fontWeight = weight ?: fontWeight)
    return base.copy(
        displayLarge = base.displayLarge.heading(), displayMedium = base.displayMedium.heading(),
        displaySmall = base.displaySmall.heading(),
        headlineLarge = base.headlineLarge.heading(),
        headlineMedium = base.headlineMedium.heading().copy(fontSize = 28.sp, lineHeight = 36.sp),
        headlineSmall = base.headlineSmall.heading(),
        titleLarge = base.titleLarge.heading().copy(fontSize = 22.sp),
        titleMedium = base.titleMedium.text(FontWeight.SemiBold).copy(fontSize = 16.sp, lineHeight = 22.sp),
        titleSmall = base.titleSmall.text(FontWeight.SemiBold),
        bodyLarge = base.bodyLarge.text().copy(fontSize = 18.sp, lineHeight = 29.sp),
        bodyMedium = base.bodyMedium.text(), bodySmall = base.bodySmall.text(),
        labelLarge = base.labelLarge.text(FontWeight.SemiBold),
        labelMedium = base.labelMedium.text(FontWeight.Medium), labelSmall = base.labelSmall.text(FontWeight.Medium),
    )
}

private val shapes = Shapes(
    // Brand radii are tight (3, 4 and 6px on the web), so Sough stays square-edged.
    extraSmall = RoundedCornerShape(3.dp), small = RoundedCornerShape(4.dp), medium = RoundedCornerShape(6.dp),
    large = RoundedCornerShape(8.dp), extraLarge = RoundedCornerShape(12.dp),
)

@Composable
internal fun SoughTheme(colours: ColorScheme, content: @Composable () -> Unit) =
    MaterialTheme(colorScheme = colours, typography = typography(), shapes = shapes, content = content)
