import 'package:material_ui/material_ui.dart';

import '../semantic_colors.dart';

/// Parsed Android 12+ Material You tonal palettes (`accent1..3`, `neutral1..2`).
class MaterialYouPalette {
  const MaterialYouPalette({
    required this.accent1,
    required this.accent2,
    required this.accent3,
    required this.neutral1,
    required this.neutral2,
  });

  final Map<int, Color> accent1;
  final Map<int, Color> accent2;
  final Map<int, Color> accent3;
  final Map<int, Color> neutral1;
  final Map<int, Color> neutral2;

  /// Parses raw ARGB tonal integer maps returned by Android `DernBridgePlugin`.
  static MaterialYouPalette? fromRaw(Map<String, Map<int, int>>? raw) {
    if (raw == null) return null;
    Map<int, Color>? parseGroup(String name) {
      final src = raw[name];
      if (src == null || src.isEmpty) return null;
      return src.map((tone, argb) => MapEntry(tone, Color(argb)));
    }

    final a1 = parseGroup('accent1');
    final a2 = parseGroup('accent2');
    final a3 = parseGroup('accent3');
    final n1 = parseGroup('neutral1');
    final n2 = parseGroup('neutral2');
    if (a1 == null || a2 == null || a3 == null || n1 == null || n2 == null) {
      return null;
    }
    return MaterialYouPalette(
      accent1: a1,
      accent2: a2,
      accent3: a3,
      neutral1: n1,
      neutral2: n2,
    );
  }

  /// Builds a Material 3 [ColorScheme] for [brightness] following the official
  /// Android system tonal token mapping.
  ColorScheme toColorScheme(Brightness brightness) {
    return brightness == Brightness.light ? _lightScheme() : _darkScheme();
  }

  /// Builds harmonized semantic colors for [brightness].
  DernSemanticColors toSemanticColors(Brightness brightness) {
    final scheme = toColorScheme(brightness);
    return DernSemanticColors.fromColorScheme(scheme);
  }

  Color _tone(Map<int, Color> group, int tone, Color fallback) => group[tone] ?? fallback;

  ColorScheme _lightScheme() {
    final surface = _tone(neutral1, 10, const Color(0xFFFCFCFC));
    final surfLowest = _tone(neutral1, 0, Colors.white);
    final surfLow = _tone(neutral1, 50, const Color(0xFFF3F5F4));
    final surfContainer = _tone(neutral1, 100, const Color(0xFFEAECEB));
    final surfHighest = _tone(neutral1, 200, const Color(0xFFDADEDD));
    final surfHigh = Color.lerp(surfContainer, surfHighest, 0.5)!;

    final primary = _tone(accent1, 600, const Color(0xFF006B56));
    final onPrimary = _contrastingInk(_tone(accent1, 0, Colors.white), primary);
    final primaryContainer = _tone(accent1, 100, const Color(0xFFA0F2D6));
    final onPrimaryContainer = _contrastingInk(_tone(accent1, 900, const Color(0xFF002019)), primaryContainer);

    final secondary = _tone(accent2, 600, const Color(0xFF4B635B));
    final onSecondary = _contrastingInk(_tone(accent2, 0, Colors.white), secondary);
    final secondaryContainer = _tone(accent2, 100, const Color(0xFFCDE8DD));
    final onSecondaryContainer = _contrastingInk(_tone(accent2, 900, const Color(0xFF072019)), secondaryContainer);

    final tertiary = _tone(accent3, 600, const Color(0xFF416277));
    final onTertiary = _contrastingInk(_tone(accent3, 0, Colors.white), tertiary);
    final tertiaryContainer = _tone(accent3, 100, const Color(0xFFC5E7FF));
    final onTertiaryContainer = _contrastingInk(_tone(accent3, 900, const Color(0xFF001E2D)), tertiaryContainer);

    return ColorScheme.light(
      primary: primary,
      onPrimary: onPrimary,
      primaryContainer: primaryContainer,
      onPrimaryContainer: onPrimaryContainer,
      secondary: secondary,
      onSecondary: onSecondary,
      secondaryContainer: secondaryContainer,
      onSecondaryContainer: onSecondaryContainer,
      tertiary: tertiary,
      onTertiary: onTertiary,
      tertiaryContainer: tertiaryContainer,
      onTertiaryContainer: onTertiaryContainer,
      error: const Color(0xFFBA1A1A),
      onError: Colors.white,
      errorContainer: const Color(0xFFFFDAD6),
      onErrorContainer: const Color(0xFF410002),
      surface: surface,
      onSurface: _tone(neutral1, 900, const Color(0xFF191C1B)),
      surfaceContainerLowest: surfLowest,
      surfaceContainerLow: surfLow,
      surfaceContainer: surfContainer,
      surfaceContainerHigh: surfHigh,
      surfaceContainerHighest: surfHighest,
      onSurfaceVariant: _tone(neutral2, 700, const Color(0xFF404945)),
      outline: _tone(neutral2, 500, const Color(0xFF6F7975)),
      outlineVariant: _tone(neutral2, 200, const Color(0xFFBFC9C4)),
    );
  }

  ColorScheme _darkScheme() {
    final surface = _tone(neutral1, 900, const Color(0xFF191C1B));
    final surfLowest = _tone(neutral1, 1000, const Color(0xFF0C0E0E));
    final surfHigh = _tone(neutral1, 800, const Color(0xFF282B2A));
    final surfLow = Color.lerp(surface, surfHigh, 0.35)!;
    final surfContainer = Color.lerp(surface, surfHigh, 0.70)!;
    final surfHighest = _tone(neutral1, 700, const Color(0xFF363A38));

    final primary = _tone(accent1, 200, const Color(0xFF7DD3B8));
    final onPrimary = _contrastingInk(_tone(accent1, 800, const Color(0xFF00382C)), primary);
    final primaryContainer = _tone(accent1, 700, const Color(0xFF005141));
    final onPrimaryContainer = _contrastingInk(_tone(accent1, 100, const Color(0xFFA0F2D6)), primaryContainer);

    final secondary = _tone(accent2, 200, const Color(0xFFB1CCC2));
    final onSecondary = _contrastingInk(_tone(accent2, 800, const Color(0xFF1D352E)), secondary);
    final secondaryContainer = _tone(accent2, 700, const Color(0xFF334B44));
    final onSecondaryContainer = _contrastingInk(_tone(accent2, 100, const Color(0xFFCDE8DD)), secondaryContainer);

    final tertiary = _tone(accent3, 200, const Color(0xFFA9CBE3));
    final onTertiary = _contrastingInk(_tone(accent3, 800, const Color(0xFF0F3447)), tertiary);
    final tertiaryContainer = _tone(accent3, 700, const Color(0xFF284A5E));
    final onTertiaryContainer = _contrastingInk(_tone(accent3, 100, const Color(0xFFC5E7FF)), tertiaryContainer);

    return ColorScheme.dark(
      primary: primary,
      onPrimary: onPrimary,
      primaryContainer: primaryContainer,
      onPrimaryContainer: onPrimaryContainer,
      secondary: secondary,
      onSecondary: onSecondary,
      secondaryContainer: secondaryContainer,
      onSecondaryContainer: onSecondaryContainer,
      tertiary: tertiary,
      onTertiary: onTertiary,
      tertiaryContainer: tertiaryContainer,
      onTertiaryContainer: onTertiaryContainer,
      error: const Color(0xFFFFB4AB),
      onError: const Color(0xFF690005),
      errorContainer: const Color(0xFF93000A),
      onErrorContainer: const Color(0xFFFFDAD6),
      surface: surface,
      onSurface: _tone(neutral1, 100, const Color(0xFFE1E3E2)),
      surfaceContainerLowest: surfLowest,
      surfaceContainerLow: surfLow,
      surfaceContainer: surfContainer,
      surfaceContainerHigh: surfHigh,
      surfaceContainerHighest: surfHighest,
      onSurfaceVariant: _tone(neutral2, 200, const Color(0xFFBFC9C4)),
      outline: _tone(neutral2, 400, const Color(0xFF89938F)),
      outlineVariant: _tone(neutral2, 700, const Color(0xFF404945)),
    );
  }

  /// Ensures WCAG AA (>= 4.5:1) legibility for foreground over background.
  static Color _contrastingInk(Color preferred, Color bg) {
    final lBg = bg.computeLuminance();
    final lFg = preferred.computeLuminance();
    final contrast = (lBg > lFg ? (lBg + 0.05) / (lFg + 0.05) : (lFg + 0.05) / (lBg + 0.05));
    if (contrast >= 4.5) return preferred;
    return lBg > 0.35 ? const Color(0xFF101315) : const Color(0xFFF8FAFA);
  }
}
