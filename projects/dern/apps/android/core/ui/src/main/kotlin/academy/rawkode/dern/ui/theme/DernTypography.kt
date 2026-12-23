package academy.rawkode.dern.ui.theme

import academy.rawkode.dern.ui.R
import androidx.compose.material3.Typography
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp

/** The face of everything but codes and secrets: Hanken Grotesk. */
val DernSans: FontFamily = FontFamily(
    Font(R.font.hanken_grotesk_regular, FontWeight.Normal),
    Font(R.font.hanken_grotesk_medium, FontWeight.Medium),
    Font(R.font.hanken_grotesk_semibold, FontWeight.SemiBold),
    Font(R.font.hanken_grotesk_bold, FontWeight.Bold),
)

/** The face of passwords, codes and keys, where every character must be told apart: JetBrains Mono. */
val DernMono: FontFamily = FontFamily(
    Font(R.font.jetbrains_mono_regular, FontWeight.Normal),
    Font(R.font.jetbrains_mono_medium, FontWeight.Medium),
    Font(R.font.jetbrains_mono_semibold, FontWeight.SemiBold),
)

/**
 * JetBrains Mono joins pairs such as `!=` and `->` into one sign. A secret
 * must show the characters it has, so [DernMono] is always drawn with this.
 */
const val NO_LIGATURES = "liga 0, calt 0"

/** [this] in [DernMono], for a secret or a code. */
fun TextStyle.mono(): TextStyle =
    copy(fontFamily = DernMono, fontFeatureSettings = NO_LIGATURES, letterSpacing = 0.sp)

/** The type scale for [metrics]: Material's roles in Dern's faces, sizes and weights. */
internal fun dernTypography(metrics: DernMetrics): Typography {
    fun style(weight: FontWeight, size: TextUnit, line: TextUnit, spacing: TextUnit = 0.sp) = TextStyle(
        fontFamily = DernSans,
        fontWeight = weight,
        fontSize = size,
        lineHeight = line,
        letterSpacing = spacing,
    )
    val base = Typography().run {
        copy(
            displayLarge = displayLarge.copy(fontFamily = DernSans),
            displayMedium = displayMedium.copy(fontFamily = DernSans),
            displaySmall = displaySmall.copy(fontFamily = DernSans),
            headlineLarge = headlineLarge.copy(fontFamily = DernSans, fontWeight = FontWeight.SemiBold),
        )
    }
    return base.copy(
        headlineMedium = style(FontWeight.SemiBold, 27.sp, 34.sp, TIGHT),
        headlineSmall = style(FontWeight.SemiBold, metrics.screenTitle, 30.sp, TIGHT),
        titleLarge = style(FontWeight.SemiBold, metrics.itemTitle, 27.sp, TIGHT),
        titleMedium = style(FontWeight.SemiBold, 16.sp, 21.sp),
        titleSmall = style(FontWeight.SemiBold, 14.sp, 20.sp),
        bodyLarge = style(FontWeight.Normal, metrics.rowTitle, metrics.rowTitleLine),
        bodyMedium = style(FontWeight.Normal, metrics.rowText, metrics.rowTextLine),
        bodySmall = style(FontWeight.Normal, 13.sp, 17.sp),
        labelLarge = style(FontWeight.SemiBold, 15.sp, 20.sp),
        labelMedium = style(FontWeight.Medium, 13.sp, 17.sp),
        labelSmall = style(FontWeight.Medium, 12.sp, 16.sp),
    )
}

private val TIGHT = (-0.02).em
