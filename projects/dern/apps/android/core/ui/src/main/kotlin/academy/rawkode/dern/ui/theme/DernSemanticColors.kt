package academy.rawkode.dern.ui.theme

import androidx.compose.material3.ColorScheme
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance

/** Status colours for badges, callouts and dividers, harmonised with a [ColorScheme]. */
@Immutable
data class DernSemanticColors(
    val success: Color,
    val onSuccess: Color,
    val successContainer: Color,
    val onSuccessContainer: Color,
    val warning: Color,
    val onWarning: Color,
    val warningContainer: Color,
    val onWarningContainer: Color,
    val danger: Color,
    val onDanger: Color,
    val dangerContainer: Color,
    val onDangerContainer: Color,
    val info: Color,
    val onInfo: Color,
    val infoContainer: Color,
    val onInfoContainer: Color,
    val subtleBorder: Color,
    val divider: Color,
) {
    companion object {
        /** Builds the semantic colours from any scheme, as the Flutter app did. */
        fun fromColorScheme(
            scheme: ColorScheme,
            dark: Boolean,
            successAccent: Color? = null,
            warningAccent: Color? = null,
            infoAccent: Color? = null,
        ): DernSemanticColors {
            val success = successAccent ?: if (dark) Color(0xFF4ADE80) else Color(0xFF15803D)
            val warning = warningAccent ?: if (dark) Color(0xFFFBBF24) else Color(0xFFB45309)
            val info = infoAccent ?: scheme.tertiary

            fun containerFor(accent: Color) =
                accent.copy(alpha = if (dark) 0.20f else 0.14f).blendOver(scheme.surfaceContainerLow)

            fun onAccentFor(background: Color) =
                if (background.luminance() > 0.42f) Color(0xFF111418) else Color.White

            fun onContainerFor(accent: Color) =
                srgbLerp(accent, scheme.onSurface, if (dark) 0.45f else 0.55f)

            return DernSemanticColors(
                success = success,
                onSuccess = onAccentFor(success),
                successContainer = containerFor(success),
                onSuccessContainer = onContainerFor(success),
                warning = warning,
                onWarning = onAccentFor(warning),
                warningContainer = containerFor(warning),
                onWarningContainer = onContainerFor(warning),
                danger = scheme.error,
                onDanger = scheme.onError,
                dangerContainer = scheme.errorContainer,
                onDangerContainer = scheme.onErrorContainer,
                info = info,
                onInfo = onAccentFor(info),
                infoContainer = containerFor(info),
                onInfoContainer = onContainerFor(info),
                subtleBorder = scheme.outlineVariant.copy(alpha = if (dark) 0.38f else 0.50f),
                divider = scheme.outlineVariant.copy(alpha = if (dark) 0.28f else 0.40f),
            )
        }
    }
}

/** The semantic colours of the enclosing [DernTheme]. */
val LocalDernSemanticColors = staticCompositionLocalOf<DernSemanticColors> {
    error("DernSemanticColors read outside DernTheme")
}
