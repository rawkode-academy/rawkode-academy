import 'package:material_ui/material_ui.dart';

/// Semantic theme colors for status indicators, badges, callouts, and dividers.
class DernSemanticColors extends ThemeExtension<DernSemanticColors> {
  const DernSemanticColors({
    required this.success,
    required this.onSuccess,
    required this.successContainer,
    required this.onSuccessContainer,
    required this.warning,
    required this.onWarning,
    required this.warningContainer,
    required this.onWarningContainer,
    required this.danger,
    required this.onDanger,
    required this.dangerContainer,
    required this.onDangerContainer,
    required this.info,
    required this.onInfo,
    required this.infoContainer,
    required this.onInfoContainer,
    required this.subtleBorder,
    required this.divider,
  });

  final Color success;
  final Color onSuccess;
  final Color successContainer;
  final Color onSuccessContainer;

  final Color warning;
  final Color onWarning;
  final Color warningContainer;
  final Color onWarningContainer;

  final Color danger;
  final Color onDanger;
  final Color dangerContainer;
  final Color onDangerContainer;

  final Color info;
  final Color onInfo;
  final Color infoContainer;
  final Color onInfoContainer;

  final Color subtleBorder;
  final Color divider;

  /// Builds harmonized semantic colors from any [ColorScheme].
  factory DernSemanticColors.fromColorScheme(
    ColorScheme scheme, {
    Color? successAccent,
    Color? warningAccent,
    Color? infoAccent,
  }) {
    final isDark = scheme.brightness == Brightness.dark;
    final succBase = successAccent ??
        (isDark ? const Color(0xFF4ADE80) : const Color(0xFF15803D));
    final warnBase = warningAccent ??
        (isDark ? const Color(0xFFFBBF24) : const Color(0xFFB45309));
    final infoBase = infoAccent ?? scheme.tertiary;

    Color containerFor(Color accent) => Color.alphaBlend(
          accent.withValues(alpha: isDark ? 0.20 : 0.14),
          scheme.surfaceContainerLow,
        );

    Color onAccentFor(Color bg) =>
        bg.computeLuminance() > 0.42 ? const Color(0xFF111418) : Colors.white;

    Color onContainerFor(Color accent) => isDark
        ? Color.lerp(accent, scheme.onSurface, 0.45)!
        : Color.lerp(accent, scheme.onSurface, 0.55)!;

    return DernSemanticColors(
      success: succBase,
      onSuccess: onAccentFor(succBase),
      successContainer: containerFor(succBase),
      onSuccessContainer: onContainerFor(succBase),
      warning: warnBase,
      onWarning: onAccentFor(warnBase),
      warningContainer: containerFor(warnBase),
      onWarningContainer: onContainerFor(warnBase),
      danger: scheme.error,
      onDanger: scheme.onError,
      dangerContainer: scheme.errorContainer,
      onDangerContainer: scheme.onErrorContainer,
      info: infoBase,
      onInfo: onAccentFor(infoBase),
      infoContainer: containerFor(infoBase),
      onInfoContainer: onContainerFor(infoBase),
      subtleBorder: scheme.outlineVariant.withValues(alpha: isDark ? 0.38 : 0.50),
      divider: scheme.outlineVariant.withValues(alpha: isDark ? 0.28 : 0.40),
    );
  }

  @override
  DernSemanticColors copyWith({
    Color? success,
    Color? onSuccess,
    Color? successContainer,
    Color? onSuccessContainer,
    Color? warning,
    Color? onWarning,
    Color? warningContainer,
    Color? onWarningContainer,
    Color? danger,
    Color? onDanger,
    Color? dangerContainer,
    Color? onDangerContainer,
    Color? info,
    Color? onInfo,
    Color? infoContainer,
    Color? onInfoContainer,
    Color? subtleBorder,
    Color? divider,
  }) {
    return DernSemanticColors(
      success: success ?? this.success,
      onSuccess: onSuccess ?? this.onSuccess,
      successContainer: successContainer ?? this.successContainer,
      onSuccessContainer: onSuccessContainer ?? this.onSuccessContainer,
      warning: warning ?? this.warning,
      onWarning: onWarning ?? this.onWarning,
      warningContainer: warningContainer ?? this.warningContainer,
      onWarningContainer: onWarningContainer ?? this.onWarningContainer,
      danger: danger ?? this.danger,
      onDanger: onDanger ?? this.onDanger,
      dangerContainer: dangerContainer ?? this.dangerContainer,
      onDangerContainer: onDangerContainer ?? this.onDangerContainer,
      info: info ?? this.info,
      onInfo: onInfo ?? this.onInfo,
      infoContainer: infoContainer ?? this.infoContainer,
      onInfoContainer: onInfoContainer ?? this.onInfoContainer,
      subtleBorder: subtleBorder ?? this.subtleBorder,
      divider: divider ?? this.divider,
    );
  }

  @override
  DernSemanticColors lerp(covariant ThemeExtension<DernSemanticColors>? other, double t) {
    if (other is! DernSemanticColors) return this;
    return DernSemanticColors(
      success: Color.lerp(success, other.success, t)!,
      onSuccess: Color.lerp(onSuccess, other.onSuccess, t)!,
      successContainer: Color.lerp(successContainer, other.successContainer, t)!,
      onSuccessContainer: Color.lerp(onSuccessContainer, other.onSuccessContainer, t)!,
      warning: Color.lerp(warning, other.warning, t)!,
      onWarning: Color.lerp(onWarning, other.onWarning, t)!,
      warningContainer: Color.lerp(warningContainer, other.warningContainer, t)!,
      onWarningContainer: Color.lerp(onWarningContainer, other.onWarningContainer, t)!,
      danger: Color.lerp(danger, other.danger, t)!,
      onDanger: Color.lerp(onDanger, other.onDanger, t)!,
      dangerContainer: Color.lerp(dangerContainer, other.dangerContainer, t)!,
      onDangerContainer: Color.lerp(onDangerContainer, other.onDangerContainer, t)!,
      info: Color.lerp(info, other.info, t)!,
      onInfo: Color.lerp(onInfo, other.onInfo, t)!,
      infoContainer: Color.lerp(infoContainer, other.infoContainer, t)!,
      onInfoContainer: Color.lerp(onInfoContainer, other.onInfoContainer, t)!,
      subtleBorder: Color.lerp(subtleBorder, other.subtleBorder, t)!,
      divider: Color.lerp(divider, other.divider, t)!,
    );
  }
}

/// Convenience accessor for [DernSemanticColors] with safe fallback.
extension DernSemanticContext on BuildContext {
  DernSemanticColors get dernColors =>
      Theme.of(this).extension<DernSemanticColors>() ??
      DernSemanticColors.fromColorScheme(Theme.of(this).colorScheme);
}
